# Contributing to IronMind

Thanks for wanting to help. IronMind is an operating system on its own Rust kernel, made for AI engineers, and every part of it is open to improvement.

## Set up

| You have | Do |
|---|---|
| Any OS with Rust | `cargo test` tests everything but the kernel |
| Linux, or Windows with WSL | `./build.sh`, then `./run.sh` to boot IronMind in QEMU |
| Docker | `./demo.sh` serves IronMind in your browser |

[docs/getting-started.md](docs/getting-started.md) has every step and requirement.

## Where code lives

- `kernel/` touches hardware: boot, memory, tasks, drivers. It is tested by booting it: `python3 test.py` (or `test.py chat`, `windows`, `apps`, `users`, `held`, `attacks`, `budgets`, `rights`, `builds`, `desk`, `team`, `fix`, `arabic`, `net`, `music`).
- Every other crate (`sh`, `fs`, `llm`, `ai`, `ui`, `pe`, `wasm`, `bench`, `rt`) has no hardware access and is tested with `cargo test`.

`./iron bench security` measures the attacks, and `./iron bench unsafe` counts unsafe blocks. Every one of them has a written reason, so a new one without it stands out.

## Making a change

1. For anything bigger than a fix, open an issue first and describe what you want to change.
2. Make a branch, keep the change small, and add a test for new logic.
3. Run `cargo test`, and `python3 test.py` if you changed the kernel.
4. For a speed change, give the command, and numbers before and after, on the same machine.
5. Open a pull request that says what changed and why.

## Style

- Plain Rust, no new dependency for a few lines of code.
- Comments say why, in plain words.
- `unsafe` gets a `SAFETY:` comment that says why it holds.

## License

IronMind is licensed under MIT or Apache 2.0, at your choice. Unless you say otherwise, anything you contribute is licensed the same way, with no extra terms.

## Security

Please report security problems privately to the author, not in a public issue.
