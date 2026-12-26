//! The Qwen2 transformer.

use crate::gguf::{unpack_name, Header, Source, Stream};
use crate::ops::{self, Matrix, Quantized, BLOCK};
use crate::Error;
use ai::{parallel::for_pieces, simd::axpy};
use alloc::{vec, vec::Vec};

struct Layer {
    attention_norm: Vec<f32>,
    q: Matrix,
    k: Matrix,
    v: Matrix,
    q_bias: Vec<f32>,
    k_bias: Vec<f32>,
    v_bias: Vec<f32>,
    output: Matrix,
    ffn_norm: Vec<f32>,
    gate: Matrix,
    up: Matrix,
    down: Matrix,
}

#[derive(Default)]
struct LayerParts {
    attention_norm: Option<Vec<f32>>,
    q: Option<Matrix>,
    k: Option<Matrix>,
    v: Option<Matrix>,
    q_bias: Option<Vec<f32>>,
    k_bias: Option<Vec<f32>>,
    v_bias: Option<Vec<f32>>,
    output: Option<Matrix>,
    ffn_norm: Option<Vec<f32>>,
    gate: Option<Matrix>,
    up: Option<Matrix>,
    down: Option<Matrix>,
}

impl LayerParts {
    fn complete(self) -> Option<Layer> {
        Some(Layer {
            attention_norm: self.attention_norm?,
            q: self.q?,
            k: self.k?,
            v: self.v?,
            q_bias: self.q_bias?,
            k_bias: self.k_bias?,
            v_bias: self.v_bias?,
            output: self.output?,
            ffn_norm: self.ffn_norm?,
            gate: self.gate?,
            up: self.up?,
            down: self.down?,
        })
    }
}

pub struct Model {
    width: usize,
    heads: usize,
    /// Keys and values are shared by groups of heads.
    shared: usize,
    head: usize,
    eps: f32,
    frequencies: Vec<f32>,
    embedding: Matrix,
    /// Separate output weights. Small models reuse the embedding.
    unembedding: Option<Matrix>,
    norm: Vec<f32>,
    layers: Vec<Layer>,
    /// Longest conversation in tokens.
    pub context: usize,
    /// Rows of the vocabulary scored exactly per token, chosen by a first guess
    /// from half the bytes (see `Matrix::guess_many`); the others score -inf.
    /// 0 scores every row exactly.
    pub shortlist: usize,
    /// Keys and values of earlier tokens, by block, layer, shared head, position.
    keys: Vec<f32>,
    values: Vec<f32>,
    /// The blocks each conversation holds, for its positions in order, and those
    /// that are free.
    talks: Vec<Vec<u32>>,
    free: Vec<u32>,
    work: Work,
}

/// Answers use the 20 most likely tokens. The first guess reads the top 2 bits of
/// each weight, 42 MB for Qwen2.5 0.5B instead of 85 MB from the high halves.
/// Over 161 tokens of answers it ranked each of the 40 most likely tokens among its
/// top 426 (the 20 most likely among its top 251), so 2048 leaves a margin of
/// nearly 5, and scoring 2048 rows exactly costs about 2 MB.
// shortcut: a guess could in theory rank a top-20 token below 2048: a worst-case
// bound per row keeps nearly every row, so it proves nothing. If answers ever
// differ from SHORTLIST=0, raise it.
pub const SHORTLIST: usize = 2048;

/// Conversations take the memory for their tokens in blocks of this many, 1.5 MB
/// each for Qwen2.5 0.5B, when they need it.
pub const PLACES: usize = 64;

/// Tokens worked on in one pass over the weights.
pub const BATCH: usize = 8;

/// Room for `BATCH` tokens, each token's values after one another.
struct Work {
    x: Vec<f32>,
    h: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    mixed: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    scores: Vec<f32>,
    cos_sin: Vec<f32>,
    small: Vec<Quantized>,
    logits: Vec<f32>,
    /// Rows of the vocabulary to score exactly.
    rows: Vec<u32>,
}

impl Model {
    /// `progress` gets the share of the file that has been read, in percent.
    pub fn load<S: Source>(
        s: &mut Stream<S>,
        h: &Header,
        context: usize,
        mut progress: impl FnMut(u32),
    ) -> Result<Self, Error> {
        if h.architecture != "qwen2" {
            return Err("only Qwen2 and Qwen2.5 models are supported");
        }
        let vocabulary = h.tokens.len();
        let width = h.integer("embedding_length")?;
        let hidden = h.integer("feed_forward_length")?;
        let heads = h.integer("attention.head_count")?;
        let shared = h.integer("attention.head_count_kv")?;
        let count = h.integer("block_count")?;
        let context = context.min(h.integer("context_length")?);
        let sensible = (1..=1 << 14).contains(&width)
            && (1..=1 << 16).contains(&hidden)
            && (1..=256).contains(&heads)
            && (1..=heads).contains(&shared)
            && (1..=200).contains(&count)
            && context > 0
            && width % heads == 0
            && heads % shared == 0
            && width / heads % 2 == 0
            && width % BLOCK == 0
            && hidden % BLOCK == 0;
        if !sensible {
            return Err("the model has settings that are not supported");
        }
        let head = width / heads;
        let group = head * shared;

        let (mut embedding, mut unembedding, mut norm) = (None, None, None);
        let mut layers: Vec<LayerParts> = (0..count).map(|_| LayerParts::default()).collect();
        for t in &h.tensors {
            match t.name.as_str() {
                "token_embd.weight" => embedding = Some(t.matrix(s, vocabulary, width)?),
                "output.weight" => unembedding = Some(t.matrix(s, vocabulary, width)?),
                "output_norm.weight" => norm = Some(t.vector(s, width)?),
                name => {
                    let unknown = "the model has an unknown part";
                    let (i, part) = unpack_name(name).ok_or(unknown)?;
                    let l = layers.get_mut(i).ok_or(unknown)?;
                    match part.as_str() {
                        "attn_norm.weight" => l.attention_norm = Some(t.vector(s, width)?),
                        "attn_q.weight" => l.q = Some(t.matrix(s, width, width)?),
                        "attn_k.weight" => l.k = Some(t.matrix(s, group, width)?),
                        "attn_v.weight" => l.v = Some(t.matrix(s, group, width)?),
                        "attn_q.bias" => l.q_bias = Some(t.vector(s, width)?),
                        "attn_k.bias" => l.k_bias = Some(t.vector(s, group)?),
                        "attn_v.bias" => l.v_bias = Some(t.vector(s, group)?),
                        "attn_output.weight" => l.output = Some(t.matrix(s, width, width)?),
                        "ffn_norm.weight" => l.ffn_norm = Some(t.vector(s, width)?),
                        "ffn_gate.weight" => l.gate = Some(t.matrix(s, hidden, width)?),
                        "ffn_up.weight" => l.up = Some(t.matrix(s, hidden, width)?),
                        "ffn_down.weight" => l.down = Some(t.matrix(s, width, hidden)?),
                        _ => return Err(unknown),
                    }
                }
            }
            progress((s.pos * 100 / s.size) as u32);
        }
        let missing = "the model file is incomplete";
        let layers = layers.into_iter().map(|l| l.complete().ok_or(missing)).collect::<Result<Vec<_>, _>>()?;

        let base = h.float("rope.freq_base")?;
        let frequencies = (0..head / 2).map(|i| libm::powf(base, -2.0 * i as f32 / head as f32)).collect();
        // The vocabulary's first guess reads a quarter of its bytes, see `SHORTLIST`.
        if let Some(out) = unembedding.as_mut().or(embedding.as_mut()) {
            out.add_quarters();
        }
        let blocks = context.div_ceil(PLACES);
        let cache = count * group * blocks * PLACES;
        let zeros = |n| vec![0.0; n];
        Ok(Model {
            width,
            heads,
            shared,
            head,
            eps: h.float("attention.layer_norm_rms_epsilon")?,
            frequencies,
            embedding: embedding.ok_or(missing)?,
            unembedding,
            norm: norm.ok_or(missing)?,
            layers,
            context,
            shortlist: SHORTLIST,
            keys: zeros(cache),
            values: zeros(cache),
            talks: Vec::new(),
            free: (0..blocks as u32).rev().collect(),
            work: Work {
                x: zeros(BATCH * width),
                h: zeros(BATCH * width),
                q: zeros(BATCH * width),
                k: zeros(BATCH * group),
                v: zeros(BATCH * group),
                mixed: zeros(BATCH * width),
                gate: zeros(BATCH * hidden),
                up: zeros(BATCH * hidden),
                scores: zeros(BATCH * context),
                cos_sin: zeros(BATCH * head),
                small: (0..BATCH).map(|_| Quantized::new(hidden.max(width))).collect(),
                logits: zeros(BATCH * vocabulary),
                rows: Vec::with_capacity(2 * SHORTLIST),
            },
        })
    }

    /// Process `token` at `position`, after all earlier positions. The scores for
    /// the next token are in `logits(0)` afterwards, if asked for.
    pub fn step(&mut self, token: u32, position: usize, want_logits: bool) {
        self.steps(&[token], position, want_logits as usize);
    }

    /// Process up to `BATCH` tokens at the positions from `position` on, after all
    /// earlier positions, reading the weights once. The scores for the token after
    /// each of the last `want` of them are in `logits(0..want)` afterwards.
    pub fn steps(&mut self, tokens: &[u32], position: usize, want: usize) {
        let places: [(usize, usize); BATCH] = core::array::from_fn(|j| (0, position + j));
        self.steps_at(tokens, &places[..tokens.len()], want);
    }

    /// Make sure conversation `talk` has memory for its first `tokens` positions.
    /// False if there is not enough left; it keeps what it has.
    pub fn reserve(&mut self, talk: usize, tokens: usize) -> bool {
        if self.talks.len() <= talk {
            self.talks.resize_with(talk + 1, Vec::new);
        }
        let more = tokens.div_ceil(PLACES).saturating_sub(self.talks[talk].len());
        if tokens > self.context || more > self.free.len() {
            return false;
        }
        let from = self.free.len() - more;
        self.talks[talk].extend(self.free.drain(from..).rev());
        true
    }

    /// Conversation `talk` is over: its memory is free for others.
    pub fn release(&mut self, talk: usize) {
        if let Some(blocks) = self.talks.get_mut(talk) {
            self.free.extend(blocks.drain(..).rev());
        }
    }

    /// Positions that no conversation has memory for yet.
    #[cfg(test)]
    pub fn unused(&self) -> usize {
        self.free.len() * PLACES
    }

    /// Give conversation `to` the first `n` positions of `from`. Both have memory for them.
    pub fn copy_talk(&mut self, from: usize, to: usize, n: usize) {
        let (per_block, part) = (self.per_block(), PLACES * self.head);
        for (b, start) in (0..n).step_by(PLACES).enumerate() {
            let (from, to) = (self.talks[from][b] as usize * per_block, self.talks[to][b] as usize * per_block);
            let len = PLACES.min(n - start) * self.head;
            for list in [&mut self.keys, &mut self.values] {
                for at in (0..per_block).step_by(part) {
                    list.copy_within(from + at..from + at + len, to + at);
                }
            }
        }
    }

    fn per_block(&self) -> usize {
        self.layers.len() * self.shared * PLACES * self.head
    }

    /// As `steps`, for tokens that may belong to different conversations: token j
    /// is at `places[j]`, (conversation, position), after all earlier positions of
    /// its conversation. Several conversations share one pass over the weights.
    pub fn steps_at(&mut self, tokens: &[u32], places: &[(usize, usize)], want: usize) {
        let n = tokens.len();
        assert!((1..=BATCH).contains(&n) && want <= n && places.len() == n);
        for &(t, p) in places {
            assert!(self.reserve(t, p + 1), "no memory left for this conversation");
        }
        let (per_block, talks) = (self.per_block(), &self.talks);
        let (head, width, per_group) = (self.head, self.width, self.heads / self.shared);
        let (group, hidden) = (self.shared * head, self.layers[0].gate.rows);
        let w = &mut self.work;
        for (j, &t) in tokens.iter().enumerate() {
            self.embedding.row(t as usize, &mut w.x[j * width..][..width]);
            for (i, f) in self.frequencies.iter().enumerate() {
                let (sin, cos) = libm::sincosf(places[j].1 as f32 * f);
                w.cos_sin[j * head + i] = cos;
                w.cos_sin[j * head + head / 2 + i] = sin;
            }
        }
        let shrink = 1.0 / libm::sqrtf(head as f32);
        let small = |w: &mut Work, from: &[f32], len: usize| {
            for (q, part) in w.small.iter_mut().zip(from.chunks_exact(len)) {
                q.set(part);
            }
        };

        for (layer, l) in self.layers.iter().enumerate() {
            // Attention: mix in information from earlier tokens.
            for j in 0..n {
                let r = j * width..(j + 1) * width;
                normalize(&mut w.h[r.clone()], &w.x[r], &l.attention_norm, self.eps);
            }
            let h = core::mem::take(&mut w.h);
            small(w, &h[..n * width], width);
            w.h = h;
            for (m, bias, out) in [(&l.q, &l.q_bias, &mut w.q), (&l.k, &l.k_bias, &mut w.k), (&l.v, &l.v_bias, &mut w.v)] {
                let out = &mut out[..n * m.rows];
                m.apply_many(&w.small[..n], out);
                out.chunks_exact_mut(m.rows).for_each(|o| axpy(o, 1.0, bias));
            }
            for j in 0..n {
                let cos_sin = &w.cos_sin[j * head..][..head];
                let (q, k) = (&mut w.q[j * width..][..width], &mut w.k[j * group..][..group]);
                for part in q.chunks_exact_mut(head).chain(k.chunks_exact_mut(head)) {
                    ops::rotate(part, cos_sin);
                }
            }
            let at = |t: usize, g: usize, p: usize| {
                talks[t][p / PLACES] as usize * per_block + ((layer * self.shared + g) * PLACES + p % PLACES) * head
            };
            for (j, &(t, p)) in places.iter().enumerate() {
                for g in 0..self.shared {
                    let from = j * group + g * head;
                    self.keys[at(t, g, p)..][..head].copy_from_slice(&w.k[from..][..head]);
                    self.values[at(t, g, p)..][..head].copy_from_slice(&w.v[from..][..head]);
                }
            }
            w.mixed[..n * width].fill(0.0);
            // One core per token. A single one is not worth sharing.
            let mut each: Vec<_> = w.scores.chunks_exact_mut(self.context).zip(w.mixed.chunks_exact_mut(width)).take(n).collect();
            let (all_q, keys, values) = (&w.q, &self.keys, &self.values);
            for_pieces(&mut each, 1, |j, piece| {
                let ((scores, mixed), (t, p)) = (&mut piece[0], places[j]);
                // Each token sees itself and the tokens before it.
                let scores = &mut scores[..=p];
                let q = &all_q[j * width..][..width];
                for (i, (q, out)) in q.chunks_exact(head).zip(mixed.chunks_exact_mut(head)).enumerate() {
                    let g = i / per_group;
                    for (b, part) in scores.chunks_mut(PLACES).enumerate() {
                        ops::dots(q, &keys[at(t, g, b * PLACES)..][..part.len() * head], part);
                    }
                    ops::softmax(scores, shrink);
                    for (b, part) in scores.chunks(PLACES).enumerate() {
                        ops::mix(part, &values[at(t, g, b * PLACES)..][..part.len() * head], out);
                    }
                }
            });
            let mixed = core::mem::take(&mut w.mixed);
            small(w, &mixed[..n * width], width);
            w.mixed = mixed;
            l.output.apply_many(&w.small[..n], &mut w.h[..n * width]);
            axpy(&mut w.x[..n * width], 1.0, &w.h[..n * width]);

            // Feed-forward: process each token on its own.
            for j in 0..n {
                let r = j * width..(j + 1) * width;
                normalize(&mut w.h[r.clone()], &w.x[r], &l.ffn_norm, self.eps);
            }
            let h = core::mem::take(&mut w.h);
            small(w, &h[..n * width], width);
            w.h = h;
            l.gate.apply_many(&w.small[..n], &mut w.gate[..n * hidden]);
            l.up.apply_many(&w.small[..n], &mut w.up[..n * hidden]);
            ops::silu(&mut w.gate[..n * hidden]);
            ops::mul(&mut w.gate[..n * hidden], &w.up[..n * hidden], 1.0);
            let gate = core::mem::take(&mut w.gate);
            small(w, &gate[..n * hidden], hidden);
            w.gate = gate;
            l.down.apply_many(&w.small[..n], &mut w.h[..n * width]);
            axpy(&mut w.x[..n * width], 1.0, &w.h[..n * width]);
        }
        if want > 0 {
            let first = n - want;
            for j in first..n {
                let r = j * width..(j + 1) * width;
                normalize(&mut w.h[r.clone()], &w.x[r], &self.norm, self.eps);
            }
            let h = core::mem::take(&mut w.h);
            small(w, &h[first * width..n * width], width);
            w.h = h;
            let out = self.unembedding.as_ref().unwrap_or(&self.embedding);
            let logits = &mut w.logits[..want * out.rows];
            let split = out.packed.as_ref().is_some_and(|p| !p.low.is_empty());
            if self.shortlist == 0 || !split {
                out.apply_many(&w.small[..want], logits);
            } else {
                out.guess_many(&w.small[..want], logits);
                let mut least = [0; BATCH];
                let guesses = &*logits;
                for_pieces(&mut least[..want], 1, |j, least| {
                    least[0] = ops::least_key(&guesses[j * out.rows..][..out.rows], self.shortlist);
                });
                for ((x, logits), least) in w.small[..want].iter().zip(logits.chunks_exact_mut(out.rows)).zip(least) {
                    w.rows.clear();
                    ops::from_key(logits, least, &mut w.rows);
                    logits.fill(f32::NEG_INFINITY);
                    out.apply_rows(x, &w.rows, logits);
                }
            }
        }
    }

    /// Scores for the token after the `j`-th of the tokens with scores asked for.
    pub fn logits(&mut self, j: usize) -> &mut [f32] {
        let vocabulary = self.work.logits.len() / BATCH;
        &mut self.work.logits[j * vocabulary..][..vocabulary]
    }
}

/// out = x / rms(x) * weights
fn normalize(out: &mut [f32], x: &[f32], weights: &[f32], eps: f32) {
    let mean = ops::dot(x, x) / x.len() as f32;
    out.copy_from_slice(x);
    ops::mul(out, weights, 1.0 / libm::sqrtf(mean + eps));
}

