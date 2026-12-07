//! A device event socket that wakes only for the subsystems asked for.
//!
//! The same file is in NIRUBAR, NIRUNOTIFY and NIRUWM (`niructl session`);
//! keep the copies in step.
//!
//! A plain `NETLINK_KOBJECT_UEVENT` socket on the kernel's broadcast wakes
//! for every device event on the machine, and some devices send many: a
//! thermal zone under load reports about once a second. So:
//!
//! - With udev running (`/run/udev/control`, systemd-udevd or eudev) the
//!   socket reads udev's broadcast (netlink group 2), sent after udev has
//!   handled an event. Each of those messages has a fixed header with a
//!   hash of its subsystem, so a classic BPF filter (`SO_ATTACH_FILTER`)
//!   lets the kernel drop the other subsystems before the process wakes.
//!   This is the encoding libudev's own monitor filter uses.
//! - Without udev (a container, a minimal system) the socket reads the
//!   kernel's broadcast (group 1) unfiltered: its text has no fixed place
//!   for the subsystem. A filter that cannot be attached also leaves the
//!   socket unfiltered.
//!
//! Callers still check the subsystem of what they read: [`properties`]
//! gives the NUL-separated `KEY=value` part of either kind of message.

// A shared file: not every copy uses every part.
#![allow(dead_code)]

use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};

/// Where the events come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// udev's broadcast with the kernel dropping other subsystems.
    UdevFiltered,
    /// udev's broadcast, every subsystem (the filter was refused).
    Udev,
    /// The kernel's broadcast, every subsystem.
    Kernel,
}

pub struct UeventSocket {
    fd: OwnedFd,
    source: Source,
}

const KERNEL_GROUP: u32 = 1;
const UDEV_GROUP: u32 = 2;
/// `libudev\0`, then the big-endian magic, then host-order sizes and the
/// big-endian MurmurHash2 of the subsystem.
const PREFIX: &[u8] = b"libudev\0";
const MAGIC: u32 = 0xfeed_cafe;
const MAGIC_OFFSET: u32 = 8;
const PROPERTIES_OFFSET: usize = 16;
const SUBSYSTEM_HASH_OFFSET: u32 = 24;
const HEADER_MIN: usize = 40;

impl UeventSocket {
    /// Open a socket for these subsystems (`power_supply`, `drm`, ...).
    /// `NIRU_UEVENT_KERNEL=1` forces the kernel's broadcast.
    pub fn open(subsystems: &[&str]) -> Option<Self> {
        let udev = std::env::var_os("NIRU_UEVENT_KERNEL").is_none()
            && std::path::Path::new("/run/udev/control").exists();
        if udev {
            if let Some(fd) = bind(UDEV_GROUP) {
                let source = if !subsystems.is_empty() && attach(fd.as_raw_fd(), subsystems) {
                    Source::UdevFiltered
                } else {
                    Source::Udev
                };
                return Some(Self { fd, source });
            }
        }
        bind(KERNEL_GROUP).map(|fd| Self {
            fd,
            source: Source::Kernel,
        })
    }

    pub fn source(&self) -> Source {
        self.source
    }
}

impl AsRawFd for UeventSocket {
    fn as_raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

impl IntoRawFd for UeventSocket {
    fn into_raw_fd(self) -> RawFd {
        self.fd.into_raw_fd()
    }
}

impl From<UeventSocket> for OwnedFd {
    fn from(socket: UeventSocket) -> Self {
        socket.fd
    }
}

fn bind(group: u32) -> Option<OwnedFd> {
    // SAFETY: plain syscall; the result is checked.
    let raw = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if raw < 0 {
        return None;
    }
    // SAFETY: a fresh descriptor nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: a zeroed sockaddr_nl with family and groups set is valid.
    let bound = unsafe {
        let mut address: libc::sockaddr_nl = std::mem::zeroed();
        address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        address.nl_groups = group;
        libc::bind(
            fd.as_raw_fd(),
            (&address as *const libc::sockaddr_nl).cast(),
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        ) == 0
    };
    bound.then_some(fd)
}

/// One classic BPF instruction (`struct sock_filter`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Instruction {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

/// `struct sock_fprog`.
#[repr(C)]
struct Program {
    len: libc::c_ushort,
    filter: *const Instruction,
}

const LOAD_WORD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS (big-endian load)
const JUMP_EQUAL: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const RETURN: u16 = 0x06; // BPF_RET | BPF_K
const PASS: u32 = u32::MAX;
const DROP: u32 = 0;

fn step(code: u16, jt: u8, jf: u8, k: u32) -> Instruction {
    Instruction { code, jt, jf, k }
}

/// Pass messages without udev's magic (as libudev does) and udev messages
/// of these subsystems; drop the rest.
fn program(subsystems: &[&str]) -> Vec<Instruction> {
    let mut out = vec![
        step(LOAD_WORD, 0, 0, MAGIC_OFFSET),
        step(JUMP_EQUAL, 1, 0, MAGIC),
        step(RETURN, 0, 0, PASS),
        step(LOAD_WORD, 0, 0, SUBSYSTEM_HASH_OFFSET),
    ];
    for subsystem in subsystems {
        out.push(step(JUMP_EQUAL, 0, 1, murmur2(subsystem.as_bytes())));
        out.push(step(RETURN, 0, 0, PASS));
    }
    out.push(step(RETURN, 0, 0, DROP));
    out
}

fn attach(fd: RawFd, subsystems: &[&str]) -> bool {
    let instructions = program(subsystems);
    let Ok(len) = libc::c_ushort::try_from(instructions.len()) else {
        return false;
    };
    let program = Program {
        len,
        filter: instructions.as_ptr(),
    };
    // SAFETY: the program points at `instructions`, alive for the call; the
    // kernel copies it.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ATTACH_FILTER,
            (&program as *const Program).cast(),
            std::mem::size_of::<Program>() as libc::socklen_t,
        ) == 0
    }
}

/// MurmurHash2 with seed 0, as udev hashes the subsystem
/// (`string_hash32`; native-endian word reads, like udev).
pub fn murmur2(data: &[u8]) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let mut h = data.len() as u32;
    let mut chunks = data.chunks_exact(4);
    for chunk in &mut chunks {
        let mut k = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let rest = chunks.remainder();
    if rest.len() >= 3 {
        h ^= u32::from(rest[2]) << 16;
    }
    if rest.len() >= 2 {
        h ^= u32::from(rest[1]) << 8;
    }
    if !rest.is_empty() {
        h ^= u32::from(rest[0]);
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^ (h >> 15)
}

/// The NUL-separated `KEY=value` properties of a message: after udev's
/// header, or the kernel's text as it is (its `action@devpath` first field
/// has no `=`).
pub fn properties(message: &[u8]) -> &[u8] {
    if message.len() < HEADER_MIN || !message.starts_with(PREFIX) {
        return message;
    }
    let word = |at: usize| {
        u32::from_ne_bytes([
            message[at],
            message[at + 1],
            message[at + 2],
            message[at + 3],
        ]) as usize
    };
    let (start, len) = (word(PROPERTIES_OFFSET), word(PROPERTIES_OFFSET + 4));
    let start = start.min(message.len());
    &message[start..start.saturating_add(len).min(message.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A message as udev broadcasts it.
    fn udev_message(subsystem: &str, properties: &str) -> Vec<u8> {
        let mut out = PREFIX.to_vec();
        out.extend_from_slice(&MAGIC.to_be_bytes());
        out.extend_from_slice(&(HEADER_MIN as u32).to_ne_bytes()); // header size
        out.extend_from_slice(&(HEADER_MIN as u32).to_ne_bytes()); // properties at
        out.extend_from_slice(&(properties.len() as u32).to_ne_bytes());
        out.extend_from_slice(&murmur2(subsystem.as_bytes()).to_be_bytes());
        out.extend_from_slice(&[0; 12]); // devtype hash, tag bloom
        out.extend_from_slice(properties.as_bytes());
        out
    }

    #[test]
    fn murmur2_matches_udev() {
        // udev's string_hash32 (systemd MurmurHash2, seed 0), as read back
        // from libudev's own filter with SO_GET_FILTER.
        assert_eq!(murmur2(b""), 0);
        assert_eq!(murmur2(b"power_supply"), 0xb1ac_bcca);
        assert_eq!(murmur2(b"thermal"), 0x4eaa_65f2);
    }

    #[test]
    fn the_program_is_libudevs() {
        // libudev 255's filter for drm and power_supply (read back with
        // SO_GET_FILTER), less its final unreachable "pass".
        let libudev = [
            (0x20, 0, 0, 0x8),
            (0x15, 1, 0, 0xfeed_cafe),
            (0x06, 0, 0, 0xffff_ffff),
            (0x20, 0, 0, 0x18),
            (0x15, 0, 1, 0x1666_4179),
            (0x06, 0, 0, 0xffff_ffff),
            (0x20, 0, 0, 0x18),
            (0x15, 0, 1, 0xb1ac_bcca),
            (0x06, 0, 0, 0xffff_ffff),
            (0x06, 0, 0, 0),
        ];
        let ours: Vec<_> = program(&["drm", "power_supply"])
            .iter()
            .map(|i| (i.code, i.jt, i.jf, i.k))
            .collect();
        let mut libudev = libudev.to_vec();
        // libudev loads the hash again before each comparison; ours loads it
        // once (the accumulator is not changed by a jump).
        libudev.remove(6);
        assert_eq!(ours, libudev);
    }

    #[test]
    fn properties_of_both_kinds() {
        let kernel = b"change@/d/AC\0ACTION=change\0SUBSYSTEM=power_supply\0";
        assert_eq!(properties(kernel), kernel);
        let udev = udev_message("drm", "ACTION=change\0SUBSYSTEM=drm\0HOTPLUG=1\0");
        assert_eq!(
            properties(&udev),
            b"ACTION=change\0SUBSYSTEM=drm\0HOTPLUG=1\0"
        );
        // A lying header never reads out of bounds.
        let mut bad = udev.clone();
        bad[16..20].copy_from_slice(&u32::MAX.to_ne_bytes());
        assert_eq!(properties(&bad), b"");
    }

    #[test]
    fn the_kernel_runs_the_filter() {
        // The same program on a local datagram pair: what the kernel lets
        // through is what a netlink socket would get.
        let mut pair = [0; 2];
        // SAFETY: plain syscall into a local array.
        let made = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
                0,
                pair.as_mut_ptr(),
            )
        };
        assert_eq!(made, 0);
        // SAFETY: fresh descriptors owned here.
        let (rx, tx) = unsafe { (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1])) };
        assert!(attach(rx.as_raw_fd(), &["power_supply", "backlight"]));
        let send = |message: &[u8]| {
            // SAFETY: sends a local buffer of its own length.
            unsafe { libc::send(tx.as_raw_fd(), message.as_ptr().cast(), message.len(), 0) };
        };
        send(&udev_message("thermal", "SUBSYSTEM=thermal\0"));
        send(&udev_message("power_supply", "SUBSYSTEM=power_supply\0"));
        send(&udev_message("drm", "SUBSYSTEM=drm\0"));
        send(b"change@/d/x\0SUBSYSTEM=thermal\0"); // no magic: passed
        send(&udev_message("backlight", "SUBSYSTEM=backlight\0"));
        let mut got = Vec::new();
        let mut buffer = [0u8; 512];
        loop {
            // SAFETY: reads into a local buffer of the given length.
            let n = unsafe {
                libc::recv(
                    rx.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n <= 0 {
                break;
            }
            got.push(String::from_utf8_lossy(properties(&buffer[..n as usize])).into_owned());
        }
        assert_eq!(
            got,
            [
                "SUBSYSTEM=power_supply\0",
                "change@/d/x\0SUBSYSTEM=thermal\0",
                "SUBSYSTEM=backlight\0"
            ]
        );
    }
}
