# The shell, users and file rights

[← Back to IronMind](../README.md)

One shell runs in the Terminal window and on the serial port. The kernel checks file rights on every operation.

## The shell

The Terminal window and the serial port run the same shell, written in Rust for IronMind. It has 130 commands and the shell language most scripts use:

- **Files:** `ls` (with `-l`, `-a`, `-R`, `-h`, `-t`, `-S`), `cd`, `pwd`, `cat`, `cp`, `mv`, `rm -r`, `mkdir -p`, `touch`, `tree`, `find`, `du`, `df`, `stat`, `less`.
- **Text:** `grep` (with regular expressions and `-i -v -n -c -r -o -w -E -A -B -C`), `sed`, `sort` (with keys), `uniq`, `cut`, `tr`, `head`, `tail`, `wc`, `diff`, `paste`, `column`, `xargs`, `base64`, `sha256sum`, `hexdump`, `bc`, and more.
- **System:** `ps`, `top`, `kill`, `free`, `uptime`, `date`, `cal`, `uname`, `neofetch`, `lscpu`, `lspci`, `lsusb`, `dmesg`, `reboot`, `shutdown`.
- **Language:** pipes, `>`, `>>`, `<`, `2>&1`, `&&`, `||`, `;`, variables, `$(...)`, `$((...))`, quotes, `*` and `?` and `[...]` in file names, `if`, `for`, `while`, `until`, functions, `alias`, `source`, and `!!` for the last command.
- **Typing:** colors, Tab completion of commands and paths, suggestions from history (Right arrow takes them), Up and Down for history, Ctrl+C stops a command, Ctrl+L clears, Ctrl+A, E, U, K and W edit the line, Page Up and the mouse wheel scroll.
- **Users:** `su`, `passwd`, `useradd`, `userdel`, `users`, `whoami`, `id`, `chmod`, `chown`.
- **Teams:** `team`, `tell`; see [Teams of machines](teams.md).
- **IronMind:** `run`, `chat`, `ask`, `app`, `edit <file>` (opens Editor), `open <app>`.

`help` lists every command, `help <command>` explains one. Each shell has its own memory: a mistake in a command restarts only that shell, and the system keeps running.

Compared with bash and GNU coreutils on the same Linux computer, with the same inputs, every tested case gives the same output. Most commands are as fast or faster, and a 20000-round `while` loop takes 63 ms against 126 ms in bash. Some are still slower: sorting by several keys (400 ms against 181 ms), `base64` (77 ms against 40 ms) and `sha256sum` (50 ms against 28 ms).

## Users and file rights

Every file and folder has an owner. The owner can always read and change it, root can do anything, and everyone else gets the rights set with `chmod`: `644` or `o+r` lets them read, `666` or `a+w` lets them change it too, and `600` closes it. To reach a file you need to be able to read every folder above it, so a private folder hides everything inside it. The kernel checks these rights on every file operation, whether it comes from a shell, an app, an AI job or the Files window. A job has the rights of the user who started it.

| Folder | Owner | Others |
|---|---|---|
| `/etc` (with `/etc/users`, readable by root only) | root | read |
| `/home/<user>` | the user | nothing |
| `/tmp`, `/models` | root | read and add; only the owner of a file can delete it |
| `/apps`, everything else root makes | root | read |

```
useradd youssef        # root only: a user with a private /home/youssef
passwd youssef         # typed twice, never shown
su youssef             # root needs no password; anyone else does
chmod 600 notes.txt    # only I can read it
exit                   # back to who you were before su
```

Passwords are stored salted and stretched (20,000 rounds of SHA-256, about 20 ms per check), and a wrong one waits 2 seconds before saying so. While root has no password, shells start as root, as on a new machine. After `passwd` for root they start as `guest`, who can read shared files and write only in `/tmp`.

`find`, `tree`, `du` and `ls -R` ask the kernel for a whole folder tree in one call. The file table is kept in memory sorted by path, so a folder and everything in it is one range of it, and nothing is read from disk. On 20,400 files, one pass looking for a name takes 0.63 ms, 2.8 times faster than listing folder by folder, even before counting the trip between the shell and the kernel that each folder would cost. Folders you may not read are skipped.

Disks made by earlier versions keep working: their files become root's, readable by everyone, and the file table is rewritten in the new format on the first change.
