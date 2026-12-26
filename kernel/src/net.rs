//! Network: the virtio network card that virtual machines offer, TCP/IP from
//! smoltcp, an address from DHCP, names from DNS, and HTTP downloads.
//!
//! The card is polled while a command waits for the network, so nothing here
//! needs an interrupt.
//! shortcut: virtio only, no HTTPS; real PCs need an Intel or Realtek driver,
//! and HTTPS a TLS library, once there is a package manager to use them.

use crate::cpu::{self, inb, inl, inw, outb, outl, outw};
use crate::pci;
use crate::sched::{self, Mutex};
use alloc::alloc::{alloc_zeroed, Layout};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, AtomicU16, Ordering};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Loopback, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::Instant;
use smoltcp::wire::{ArpOperation, ArpPacket, ArpRepr, DnsQueryType, EthernetAddress, EthernetFrame, EthernetProtocol};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, Ipv4Address};

// Registers of a legacy virtio device, in its first I/O range.
const FEATURES: u16 = 0x00;
const DRIVER_FEATURES: u16 = 0x04;
const QUEUE_PAGE: u16 = 0x08;
const QUEUE_SIZE: u16 = 0x0C;
const QUEUE_SELECT: u16 = 0x0E;
const QUEUE_NOTIFY: u16 = 0x10;
const STATUS: u16 = 0x12;
const MAC: u16 = 0x14;
const HAS_MAC: u32 = 1 << 5;
const RECEIVE: u16 = 0;
const SEND: u16 = 1;
/// The header virtio puts before each packet, without merged buffers.
const HEADER: usize = 10;
const BUFFER: usize = 2048;
const MTU: usize = 1514;
/// Give up after this long without a packet.
const WAIT_US: u64 = 15_000_000;
/// Without an answer from DHCP for this long, a machine makes its own address.
const DHCP_MS: u64 = 3000;

#[repr(C)]
struct Descriptor {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

/// One queue in the legacy layout: descriptors, the driver's ring, then on the
/// next page the device's ring. Descriptor `i` always uses buffer `i`.
struct Queue {
    port: u16,
    index: u16,
    size: u16,
    ring: *mut u8,
    buffers: *mut u8,
    used_seen: u16,
    /// Send queue only: descriptors the device has not given back yet.
    in_flight: u16,
}

impl Queue {
    fn new(port: u16, index: u16) -> Option<Self> {
        outw(port + QUEUE_SELECT, index);
        let size = inw(port + QUEUE_SIZE);
        if size == 0 {
            return None;
        }
        let n = size as usize;
        let ring_size = Self::used_at(n) + (6 + 8 * n).next_multiple_of(4096);
        // SAFETY: the size is not zero.
        let ring = unsafe { alloc_zeroed(Layout::from_size_align(ring_size, 4096).ok()?) };
        let buffers = unsafe { alloc_zeroed(Layout::from_size_align(n * BUFFER, 4096).ok()?) };
        if ring.is_null() || buffers.is_null() {
            return None;
        }
        let q = Queue { port, index, size, ring, buffers, used_seen: 0, in_flight: 0 };
        let flags = if index == RECEIVE { 2 } else { 0 }; // the device writes into receive buffers
        for i in 0..n {
            let d = Descriptor { addr: q.buffer(i) as u64, len: BUFFER as u32, flags, next: 0 };
            // SAFETY: `ring` begins with `n` descriptors.
            unsafe { write_volatile((ring as *mut Descriptor).add(i), d) };
        }
        // Memory is mapped one to one, so the address the device needs is the pointer.
        outl(port + QUEUE_PAGE, (ring as usize >> 12) as u32);
        Some(q)
    }
    fn used_at(n: usize) -> usize {
        (16 * n + 6 + 2 * n).next_multiple_of(4096)
    }
    fn buffer(&self, i: usize) -> *mut u8 {
        // SAFETY: `i` is below `size`, and there are that many buffers.
        unsafe { self.buffers.add(i * BUFFER) }
    }
    fn avail(&self) -> *mut u16 {
        // SAFETY: follows the descriptors, inside the ring: see `used_at`.
        unsafe { self.ring.add(16 * self.size as usize) as *mut u16 }
    }
    fn used(&self) -> *mut u16 {
        // SAFETY: inside the ring, which `new` made this long.
        unsafe { self.ring.add(Self::used_at(self.size as usize)) as *mut u16 }
    }
    /// Hand descriptor `i` to the device, `len` bytes long.
    fn offer(&mut self, i: u16, len: u32) {
        // SAFETY: `i` is below `size`, and the list in `avail` has `size` places after two words.
        // The device reads the entry only once its count goes up.
        unsafe {
            let d = (self.ring as *mut Descriptor).add(i as usize);
            write_volatile(&raw mut (*d).len, len);
            let idx = read_volatile(self.avail().add(1));
            write_volatile(self.avail().add(2 + (idx % self.size) as usize), i);
            fence(Ordering::SeqCst);
            write_volatile(self.avail().add(1), idx.wrapping_add(1));
            fence(Ordering::SeqCst);
        }
        outw(self.port + QUEUE_NOTIFY, self.index);
    }
    /// The next (descriptor, length) the device has finished with.
    fn take(&mut self) -> Option<(u16, usize)> {
        fence(Ordering::SeqCst);
        // SAFETY: the count is the second word of `used`.
        if unsafe { read_volatile(self.used().add(1)) } == self.used_seen {
            return None;
        }
        // SAFETY: `used` has `size` pairs after two words.
        let entry = unsafe { (self.used().add(2) as *mut u32).add(2 * (self.used_seen % self.size) as usize) };
        let (id, len) = unsafe { (read_volatile(entry), read_volatile(entry.add(1))) };
        self.used_seen = self.used_seen.wrapping_add(1);
        // Whatever the card says, it is one of the buffers.
        Some((id as u16 % self.size, len as usize))
    }
    /// Count the sent packets the device is done with.
    fn reclaim(&mut self) {
        while self.take().is_some() {
            self.in_flight -= 1;
        }
    }
}

pub struct Card {
    mac: [u8; 6],
    receive: Queue,
    send: Queue,
    /// Packets received, to tell whether the network is still answering.
    received: u64,
}

// The card's memory belongs to it alone, behind the network's lock.
// SAFETY: see above.
unsafe impl Send for Card {}

impl Card {
    fn start() -> Option<Self> {
        let dev = pci::find(0x02_00_00, |d| d.read(0) == 0x1000_1AF4 && d.read(0x10) & 1 == 1)?;
        dev.enable();
        let port = (dev.read(0x10) & 0xFFFC) as u16;
        outb(port + STATUS, 0); // reset
        outb(port + STATUS, 1 | 2); // seen, and a driver is here
        let features = inl(port + FEATURES);
        outl(port + DRIVER_FEATURES, features & HAS_MAC);
        let mut receive = Queue::new(port, RECEIVE)?;
        let send = Queue::new(port, SEND)?;
        outb(port + STATUS, 1 | 2 | 4); // ready
        for i in 0..receive.size {
            receive.offer(i, BUFFER as u32);
        }
        let mut mac = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
        if features & HAS_MAC != 0 {
            for (i, b) in mac.iter_mut().enumerate() {
                *b = inb(port + MAC + i as u16);
            }
        }
        Some(Card { mac, receive, send, received: 0 })
    }
}

pub struct Received<'a>(&'a mut Queue, u16, usize);
pub struct Sending<'a>(&'a mut Queue);

impl RxToken for Received<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        let Received(q, id, len) = self;
        let len = len.clamp(HEADER, BUFFER) - HEADER;
        // SAFETY: `take` bounds `id`, and the length is bounded here. The device has given the
        // buffer back and gets it again only after `f`.
        let r = f(unsafe { core::slice::from_raw_parts(q.buffer(id as usize).add(HEADER), len) });
        q.offer(id, BUFFER as u32);
        r
    }
}

impl TxToken for Sending<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let q = self.0;
        let len = len.min(BUFFER - HEADER);
        // Descriptors go out and come back in order, so the next free one follows
        // the ones in flight. `transmit` made sure there is one.
        let id = q.used_seen.wrapping_add(q.in_flight) % q.size;
        let buffer = q.buffer(id as usize);
        // SAFETY: `id` is below `size`, and a buffer has more than HEADER bytes.
        unsafe { core::ptr::write_bytes(buffer, 0, HEADER) };
        // SAFETY: smoltcp asks for at most the largest packet that `capabilities` allowed, which
        // fits. The device does not have this buffer: `transmit` saw a free one.
        let r = f(unsafe { core::slice::from_raw_parts_mut(buffer.add(HEADER), len) });
        q.in_flight += 1;
        q.offer(id, (HEADER + len) as u32);
        r
    }
}

impl Device for Card {
    type RxToken<'a> = Received<'a>;
    type TxToken<'a> = Sending<'a>;
    fn receive(&mut self, _: Instant) -> Option<(Received<'_>, Sending<'_>)> {
        self.send.reclaim();
        if self.send.in_flight == self.send.size {
            return None;
        }
        let (id, len) = self.receive.take()?;
        self.received += 1;
        Some((Received(&mut self.receive, id, len), Sending(&mut self.send)))
    }
    fn transmit(&mut self, _: Instant) -> Option<Sending<'_>> {
        self.send.reclaim();
        (self.send.in_flight < self.send.size).then(|| Sending(&mut self.send))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MTU;
        caps
    }
}

pub struct Net {
    card: Card,
    pub iface: Interface,
    pub sockets: SocketSet<'static>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    router: Option<Ipv4Address>,
    dns_servers: Vec<Ipv4Address>,
    /// When an address was first needed, in ms.
    asked: Option<u64>,
}

static NET: Mutex<Option<Net>> = Mutex::new(None);

fn now() -> Instant {
    Instant::from_micros(cpu::uptime_micros() as i64)
}

/// Find the network card. Call at boot, from the kernel. Returns its MAC address.
pub fn init() -> Option<[u8; 6]> {
    assert!(parse_url("http://10.0.2.2:8000/a/b") == Ok(("10.0.2.2", 8000, "/a/b")));
    assert!(parse_url("http://example.com") == Ok(("example.com", 80, "/")));
    assert!(parse_url("https://x").is_err() && parse_url("http://:1/").is_err());
    let mut card = Card::start()?;
    let mac = card.mac;
    let config = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
    let iface = Interface::new(config, &mut card, now());
    let mut sockets = SocketSet::new(Vec::new());
    let dhcp = sockets.add(dhcpv4::Socket::new());
    let dns = sockets.add(dns::Socket::new(&[], Vec::new()));
    NET.with(|n| *n = Some(Net { card, iface, sockets, dhcp, dns, router: None, dns_servers: Vec::new(), asked: None }));
    Some(mac)
}

/// Do something with the network, if there is one.
pub fn with<R>(f: impl FnOnce(&mut Net) -> Result<R, &'static str>) -> Result<R, &'static str> {
    NET.with(|n| f(n.as_mut().ok_or("no network card: IronMind knows the virtio card of virtual machines")?))
}

pub fn mac() -> Option<[u8; 6]> {
    NET.with(|n| n.as_ref().map(|n| n.card.mac))
}

/// A port for a connection from here: the next one, so that calls made at the
/// same time do not collide, from a start that differs after each boot.
pub fn local_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let _ = NEXT.compare_exchange(0, cpu::tsc() as u16 | 1, Ordering::Relaxed, Ordering::Relaxed);
    49152 + NEXT.fetch_add(1, Ordering::Relaxed) % 16000
}

/// An address for networks where nothing hands out addresses (RFC 3927), from the
/// card's own number.
/// shortcut: no check whether it is taken, two cards that end alike would collide;
/// ask with ARP first when teams get larger than a few hundred machines.
fn own_address(mac: [u8; 6]) -> Ipv4Address {
    Ipv4Address::new(169, 254, 1 + mac[4] % 254, mac[5])
}

impl Net {
    /// Remember that the machine at `ip` has the network card `mac`, as if it had
    /// just answered when asked. TCP/IP itself asks for one address a second.
    pub fn learn(&mut self, ip: Ipv4Address, mac: [u8; 6]) {
        let Some(own) = self.iface.ipv4_addr() else { return };
        let answer = ArpRepr::EthernetIpv4 {
            operation: ArpOperation::Reply,
            source_hardware_addr: EthernetAddress(mac),
            source_protocol_addr: ip,
            target_hardware_addr: EthernetAddress(self.card.mac),
            target_protocol_addr: own,
        };
        let mut inside = Loopback::new(Medium::Ethernet);
        let Some(send) = inside.transmit(now()) else { return };
        send.consume(EthernetFrame::<&[u8]>::header_len() + answer.buffer_len(), |bytes| {
            let mut frame = EthernetFrame::new_unchecked(bytes);
            frame.set_src_addr(EthernetAddress(mac));
            frame.set_dst_addr(EthernetAddress(self.card.mac));
            frame.set_ethertype(EthernetProtocol::Arp);
            answer.emit(&mut ArpPacket::new_unchecked(frame.payload_mut()));
        });
        self.iface.poll_ingress_single(now(), &mut inside, &mut self.sockets);
    }

    pub fn poll(&mut self) {
        let now_ms = cpu::uptime_ms();
        if self.iface.ipv4_addr().is_none() && now_ms > *self.asked.get_or_insert(now_ms) + DHCP_MS {
            let own = own_address(self.card.mac);
            self.iface.update_ip_addrs(|a| {
                let _ = a.push(IpCidr::new(own.into(), 16));
            });
        }
        self.iface.poll(now(), &mut self.card, &mut self.sockets);
        match self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            Some(dhcpv4::Event::Configured(c)) => {
                self.iface.update_ip_addrs(|a| {
                    a.clear();
                    let _ = a.push(IpCidr::Ipv4(c.address));
                });
                self.router = c.router;
                if let Some(r) = c.router {
                    let _ = self.iface.routes_mut().add_default_ipv4_route(r);
                }
                self.dns_servers = c.dns_servers.iter().copied().collect();
                let servers: Vec<IpAddress> = self.dns_servers.iter().map(|&s| IpAddress::Ipv4(s)).collect();
                self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&servers);
            }
            Some(dhcpv4::Event::Deconfigured) => {
                self.iface.update_ip_addrs(|a| a.clear());
                self.iface.routes_mut().remove_default_ipv4_route();
                self.router = None;
            }
            None => {}
        }
    }
}

/// Poll the network until `done` gives an answer. While packets come, poll
/// again at once; when none came, sleep a tick so that other tasks run. Fails
/// after `WAIT_US` without a packet.
pub(crate) fn wait<R>(mut done: impl FnMut(&mut Net) -> Option<Result<R, &'static str>>) -> Result<R, &'static str> {
    let mut since = cpu::tsc();
    let mut seen = 0;
    loop {
        let (r, received) = NET.with(|n| {
            let n = n.as_mut().ok_or("no network card: IronMind knows the virtio card of virtual machines")?;
            n.poll();
            Ok::<_, &'static str>((done(n), n.card.received))
        })?;
        if let Some(r) = r {
            return r;
        }
        if received != seen {
            (since, seen) = (cpu::tsc(), received);
            continue;
        }
        if cpu::micros_since(since) > WAIT_US {
            return Err("the network did not answer in time");
        }
        sched::nap();
    }
}

pub(crate) fn configured(n: &mut Net) -> Option<Result<(), &'static str>> {
    n.iface.ipv4_addr().map(|_| Ok(()))
}

/// The network's settings, getting an address first if needed.
pub fn status(out: &mut String) -> Result<(), &'static str> {
    wait(configured)?;
    NET.with(|n| {
        let n = n.as_mut().ok_or("no network card")?;
        let m = n.card.mac;
        let _ = writeln!(out, "card     virtio, {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]);
        for a in n.iface.ip_addrs() {
            let _ = writeln!(out, "address  {a}");
        }
        if let Some(r) = n.router {
            let _ = writeln!(out, "router   {r}");
        }
        for s in &n.dns_servers {
            let _ = writeln!(out, "dns      {s}");
        }
        Ok(())
    })
}

/// "http://host[:port]/path" as (host, port, path).
pub(crate) fn parse_url(url: &str) -> Result<(&str, u16, &str), &'static str> {
    if url.starts_with("https://") {
        return Err("https is not supported yet, use http://");
    }
    let rest = url.strip_prefix("http://").ok_or("give a URL that starts with http://")?;
    let (authority, path) = rest.find('/').map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| "the port in the URL is not a number")?),
        None => (authority, 80),
    };
    if host.is_empty() {
        return Err("the URL has no host");
    }
    Ok((host, port, path))
}

pub(crate) fn resolve(host: &str) -> Result<Ipv4Address, &'static str> {
    if let Ok(ip) = host.parse::<Ipv4Address>() {
        return Ok(ip);
    }
    let query = NET.with(|n| {
        let n = n.as_mut().ok_or("no network card")?;
        let cx = n.iface.context();
        n.sockets.get_mut::<dns::Socket>(n.dns).start_query(cx, host, DnsQueryType::A).map_err(|_| "this name cannot be looked up")
    })?;
    wait(|n| match n.sockets.get_mut::<dns::Socket>(n.dns).get_query_result(query) {
        Ok(list) => Some(
            list.iter()
                .find_map(|a| match a {
                    IpAddress::Ipv4(v4) => Some(*v4),
                    #[allow(unreachable_patterns)]
                    _ => None,
                })
                .ok_or("the name has no IPv4 address"),
        ),
        Err(dns::GetQueryResultError::Pending) => None,
        Err(_) => Some(Err("the name was not found")),
    })
}

/// Download `url` with HTTP. Returns the body, at most `limit` bytes.
pub fn get(url: &str, limit: usize) -> Result<Vec<u8>, &'static str> {
    let (host, port, path) = parse_url(url)?;
    wait(configured)?;
    let ip = resolve(host)?;
    let socket = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; 256 << 10]), tcp::SocketBuffer::new(vec![0; 16 << 10]));
    let handle = NET.with(|n| {
        let n = n.as_mut().ok_or("no network card")?;
        let handle = n.sockets.add(socket);
        let local = local_port();
        let cx = n.iface.context();
        n.sockets.get_mut::<tcp::Socket>(handle).connect(cx, (IpAddress::Ipv4(ip), port), local).map_err(|_| "could not connect")?;
        Ok::<_, &'static str>(handle)
    })?;
    let request = alloc::format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: IronMind\r\nConnection: close\r\n\r\n");
    let (mut sent, mut data) = (0, Vec::new());
    let result = wait(|n| {
        let s = n.sockets.get_mut::<tcp::Socket>(handle);
        if s.can_send() && sent < request.len() {
            sent += s.send_slice(&request.as_bytes()[sent..]).unwrap_or(0);
        }
        while s.can_recv() {
            let before = data.len();
            let _ = s.recv(|chunk| (chunk.len(), data.extend_from_slice(chunk)));
            if data.len() == before {
                break;
            }
            if data.len() > limit + (16 << 10) {
                return Some(Err("the file is larger than IronMind can download yet"));
            }
        }
        match s.state() {
            tcp::State::Closed if sent == 0 => Some(Err("the server refused the connection")),
            tcp::State::Closed | tcp::State::CloseWait | tcp::State::TimeWait => Some(Ok(())),
            _ => None,
        }
    });
    NET.with(|n| {
        if let Some(n) = n.as_mut() {
            n.sockets.get_mut::<tcp::Socket>(handle).abort();
            n.poll();
            n.sockets.remove(handle);
        }
    });
    result?;
    body(data, limit)
}

/// The body of an HTTP response, if the status is 200.
fn body(mut data: Vec<u8>, limit: usize) -> Result<Vec<u8>, &'static str> {
    let end = data.windows(4).position(|w| w == b"\r\n\r\n").ok_or("the server's answer is not HTTP")?;
    let head = core::str::from_utf8(&data[..end]).map_err(|_| "the server's answer is not HTTP")?;
    match head.split(' ').nth(1) {
        Some("200") => {}
        Some("404") => return Err("the server has no such file (404)"),
        Some("301" | "302" | "307" | "308") => return Err("the server sent a redirect, give the new address"),
        _ => return Err("the server answered with an error"),
    }
    data.drain(..end + 4);
    if data.len() > limit {
        return Err("the file is larger than IronMind can download yet");
    }
    Ok(data)
}
