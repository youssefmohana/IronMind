# Teams of machines

[← Back to IronMind](../README.md)

IronMind machines on one network find each other by themselves and work together as agents. There is no server to set up. Each machine can give work to the others, and take work from them.

<p align="center"><img src="../diagrams/team.svg" alt="A team: a desktop sends commands to three nodes, encrypted, and all machines greet each other every second; one node has a language model and answers for all" width="900"></p>

## Try it

`swarm.sh` starts several light machines in QEMU, on a network that stays inside your computer:

```sh
./swarm.sh 4            # four light machines; this terminal is the first one's shell
./swarm.sh 4 desktop    # the first one has the full desktop
```

Then, in the shell:

```
team                              # who is there, how busy, with how much free memory
tell iron-4d02 uname -a           # run a command on one machine
tell any run train --wait         # on the machine that has the most time
tell all run train --wait         # on all others at once
tell all hostname | sort          # the output works in pipes, like any other
ask What is a mutex?              # without a model here, a machine that has one answers
```

## A team of your own machines

On the first machine, as root, `team new` makes a key. On each other one, type `team join <key>`. The key is kept in `/etc/team`, which only root can read. `team name <name>` renames a machine, and `team leave` takes it out.

For machines without a disk, put a file `team.txt` with the key next to the `EFI` folder on the boot drive. A second line can hold a name.

Until it has a key, a machine sends no greetings and accepts no requests.

## The light build

`./build.sh node` builds IronMind without the desktop, from the same source, into `node/EFI/BOOT/BOOTX64.EFI`.

| | Desktop | Node |
|---|---|---|
| The whole system, one file | 5.4 MB | 3.8 MB |
| Boots in QEMU with | 512 MB (256 MB is too little) | 96 MB, without a disk (80 MB is too little) |
| Kernel memory in use after boot | 15 MB, with the screen buffers at 1280 by 800 | 3.6 MB |

## How it works

```mermaid
%%{init: {"theme": "dark"}}%%
sequenceDiagram
    participant A as iron-4d01
    participant B as iron-4d02
    loop Every second
        A-->>B: signed greeting (UDP): name, load, free memory, model
        B-->>A: signed greeting
    end
    Note over A: tell iron-4d02 uname -a
    A->>B: connect (TCP)
    B->>A: a public key made for this connection
    A->>B: its own, then the command, encrypted
    B->>B: a shell of its own runs it, as guest
    B->>A: output as it comes, encrypted
    B->>A: end
    B->>B: the shell starts afresh for the next caller
```

- **Finding each other:** each machine greets the network once a second. One that has been silent for 4 seconds is gone. Without DHCP, a machine takes an address from 169.254.0.0/16 by itself.
- **Choosing:** `tell any` takes a machine that is not working for someone yet, with the most idle cores, then the most free memory.
- **Taking turns:** a machine runs one request at a time. Up to 4 can wait in line.

## Safety

- Every greeting is signed with the team's key. Commands and output are sealed with ChaCha20-Poly1305. Each connection agrees on a key of its own (X25519) and forgets it afterwards, so a recorded request cannot be sent again, and whoever learns the team's key later cannot read recorded traffic.
- Commands from others run as `guest`. `reboot`, `shutdown`, `format`, `su`, `dmesg`, and the commands for users and the team itself are refused.
- Each request gets a clean shell, without the folder and variables of the caller before it. Files that a command wrote stay on the machine.
- **Whoever has the key can run commands on every machine of the team, as guest.** Treat it as a password.
- The cryptography (HMAC-SHA256, X25519, ChaCha20-Poly1305) is written for IronMind, tested with the vectors of the standards and against OpenSSL, and **not audited**. Use teams on networks you trust, not on the open internet.

## Limits

- One local network, and up to 64 other machines. Tested with 12, all in QEMU on one computer, not on real PCs.
- `tell` shows the output when the command has ended, up to a sixth of the shell's memory: 1 MB on a machine with 128 MB. `ask` shows the answer as it comes.
- Files are not copied between machines yet.
- A job that needs more than one machine's memory cannot be split over several.
