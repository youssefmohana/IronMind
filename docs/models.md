# Language models

[← Back to IronMind](../README.md)

IronMind loads GGUF language models from its own disk and chats with them, in the Chat window or the terminal.

## Chat with a language model

Copy a Qwen2 or Qwen2.5 chat model in GGUF format to the disk while IronMind is off, then open Chat and click Load:

    wsl -e bash -l ./disk.sh disk.img put model.gguf /models/model.gguf

In the terminal: `chat` loads the first model, `ask <question>` asks it.

Speed depends on KVM, the processor's hardware virtualization. This table is from an early version; with KVM, loading now takes 0.36 s and answers come at 36.7 tokens/s. One laptop, a 0.5B model and 8 cores:

| | With KVM | Emulated |
|---|---|---|
| Loading the model | 4.8 s | 36 to 70 s |
| Answers | 22.6 tokens/s | 0.5 to 1.7 tokens/s |
| `run bench 512` | 60.8 GFLOPS | 0.9 GFLOPS |

The Docker demo uses KVM whenever the computer has it. For `run.sh` and `test.py`, Ubuntu lets you use it once your account is in the `kvm` group:

    wsl -e sudo usermod -aG kvm $(wsl -e whoami)
    wsl --shutdown

The second command stops everything that runs in WSL. `run.sh` uses KVM by itself when it can. The engine also runs on Linux, without IronMind:

    cargo run --release -p llm --example chat -- model.gguf ask "What is the capital of France?"

`THREADS=n` sets how many cores it uses. How the two compare is in [Benchmarks](benchmarks.md).

**Pinning a model.** A file next to the model with its SHA-256, such as `/models/model.gguf.sha256`, makes `chat` refuse the model unless it matches. IronMind checks it while loading, so a swapped or damaged model never runs. Make it where the model was downloaded, then copy it with the model:

    sha256sum model.gguf > model.gguf.sha256
    wsl -e bash -l ./disk.sh disk.img put model.gguf.sha256 /models/model.gguf.sha256
