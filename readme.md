# HVOS

HvOS is a small x86_64 operating system written in Rust.

## Description

Limine start the kernel, after initialisation of the core mechanics. After that the kernel runs `init` that start `hvwm` and `hvterm`.

| Program | What it is |
| --- | --- |
| `cat` | Directory listing and file dump |
| `htext` | Small text editor in its own window |
| `hvclock` | Clock in its own window |
| `hvterm` | Terminal emulator |
| `hvwm` | Window manager on the framebuffer |
| `ls` | Directory listing and file dump |
| `shell` | The shell, allow to run command and programs
| `wmtest` | Window-manager test client |

The kernel side covers paging, a scheduler, ELF loading, a VFS, an ext2 driver, a framebuffer console, and a PTY for the terminal.

## Requirements

- Rust, via the nightly pinned in [rust-toolchain.toml](rust-toolchain.toml). That file also requests the `x86_64-unknown-none` target, which userland is built for.
- `qemu-system-x86_64`
- `xorriso`, to build the ISO
- `cpio`, to pack the initrd
- A network connection the first time you build. hvrunner downloads OVMF and the five Limine boot files it puts on the ISO.

## How to run
From the repository root:

```
cargo boot
```

That builds the kernel, the userland programs, the initrd, and `target/kernel.iso`, then starts QEMU.
You do not need a kernel binary to exist beforehand.
After `cargo clean`, `cargo boot` is still the command to use.

To build the image and stop before QEMU:

```
cargo run -p hvrunner -- build
```

`cargo boot` is an alias for `hvrunner run`. `hvrunner build` and `hvrunner run` both produce the same image. `run` boots it.

QEMU is started with 2G of RAM, four CPUs, OVMF, the ISO as a CD-ROM, and the NVMe image configured in [hvrunner/Cargo.toml](hvrunner/Cargo.toml).

## Layout

```
kernel/       x86_64 kernel, custom target x86_64-hvos
userland/     programs and the uhv library
hvrunner/     builds the image and launches QEMU
limine.conf   Limine menu: kernel plus the initrd module
```

Userland programs are ordinary static `x86_64-unknown-none` executables. hvrunner keeps Limine's `BOOTX64.EFI`, `BOOTIA32.EFI`, and the BIOS/UEFI CD images under `target/limine`, and the bootable ISO at `target/kernel.iso`.


## What's next

- `ps`, to list running processes
- Threads and signals in the kernel
- Smoother window updates