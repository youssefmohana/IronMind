use super::*;

fn hex(s: &str) -> Vec<u8> {
    if s == "-" { Vec::new() } else { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }
}

fn lines(kind: &'static str) -> impl Iterator<Item = Vec<Vec<u8>>> {
    include_str!("vectors.txt").lines().filter_map(move |l| Some(l.strip_prefix(kind)?.trim().split(' ').map(hex).collect()))
}

fn key(v: &[u8]) -> [u8; 32] {
    v.try_into().unwrap()
}

#[test]
fn sha512_of_the_standard() {
    let abc = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";
    assert_eq!(sha512(&[b"abc"]).to_vec(), hex(abc));
    assert_eq!(sha512(&[b"a", b"", b"bc"]).to_vec(), hex(abc));
    let empty = "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e";
    assert_eq!(sha512(&[]).to_vec(), hex(empty));
}

#[test]
fn signatures_of_openssl() {
    let mut n = 0;
    for v in lines("sign") {
        let (k, text, sig): (_, &[u8], [u8; 64]) = (key(&v[0]), &v[1], v[2].as_slice().try_into().unwrap());
        assert!(verify(&k, text, &sig));
        // One bit anywhere makes it wrong.
        for i in [0, 100, 255, 256, 400, 511] {
            let mut bad = sig;
            bad[i / 8] ^= 1 << (i % 8);
            assert!(!verify(&k, text, &bad), "bit {i} of the signature");
        }
        let mut other = text.to_vec();
        other.push(0);
        assert!(!verify(&k, &other, &sig));
        let mut bad = k;
        bad[3] ^= 4;
        assert!(!verify(&bad, text, &sig));
        // The same signature with the order added to its second half.
        let mut twice = sig;
        let mut carry = 0;
        for (i, w) in [0x5812631a5cf5d3ed_u64, 0x14def9dea2f79cd6, 0, 0x1000000000000000].into_iter().enumerate() {
            let at = 32 + 8 * i;
            let sum = u64::from_le_bytes(twice[at..at + 8].try_into().unwrap()) as u128 + w as u128 + carry;
            twice[at..at + 8].copy_from_slice(&(sum as u64).to_le_bytes());
            carry = sum >> 64;
        }
        assert!(!verify(&k, text, &twice));
        n += 1;
    }
    assert_eq!(n, 60);
}

#[test]
fn keys_agree_as_in_openssl() {
    for v in lines("agree") {
        assert_eq!(agree(&key(&v[0]), &key(&v[1])).map(|k| k.to_vec()), Some(v[2].clone()));
    }
    let (a, b) = ([7; 32], [200; 32]);
    assert_eq!(agree(&a, &public(&b)), agree(&b, &public(&a)));
    // RFC 7748, 5.2: a thousand times over.
    let mut k = [0; 32];
    k[0] = 9;
    let mut u = k;
    for _ in 0..1000 {
        (k, u) = (agree(&k, &u).unwrap(), k);
    }
    assert_eq!(k.to_vec(), hex("684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51"));
    // Points that give everyone the same secret.
    let mut one = [0; 32];
    assert_eq!(agree(&a, &one), None);
    one[0] = 1;
    assert_eq!(agree(&a, &one), None);
}

#[test]
fn sealed_as_in_openssl() {
    for v in lines("seal") {
        let nonce: [u8; 12] = v[1].as_slice().try_into().unwrap();
        let mut data = b"head".to_vec();
        data.extend(&v[3]);
        seal(&key(&v[0]), &nonce, &v[2], &mut data, 4);
        assert_eq!(data[4..], v[4]);
        assert_eq!(open(&key(&v[0]), &nonce, &v[2], &v[4]), Some(v[3].clone()));
        for i in 0..v[4].len().min(40) {
            let mut bad = v[4].clone();
            bad[i] ^= 128;
            assert_eq!(open(&key(&v[0]), &nonce, &v[2], &bad), None);
        }
        assert_eq!(open(&key(&v[0]), &nonce, b"other", &v[4]), None);
    }
    assert_eq!(open(&[0; 32], &[0; 12], b"", b"short"), None);
}
