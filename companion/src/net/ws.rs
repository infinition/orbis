// Hand-rolled WebSocket client (RFC 6455) over an embassy-net TcpSocket.
// Kept dependency-free so it stays no_std friendly. Client-to-server frames
// are masked as required; server frames arrive unmasked.

use alloc::vec::Vec;

use embassy_net::tcp::TcpSocket;
use embassy_net::{IpAddress, Ipv4Address};
use embassy_time::{with_timeout, Duration};

pub enum Frame {
    Text(Vec<u8>),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    Close,
}

pub struct WsClient<'d> {
    socket: TcpSocket<'d>,
    rx: Vec<u8>,
    tx: Vec<u8>,
    mask_seed: u32,
    closed: bool,
}

impl<'d> WsClient<'d> {
    pub fn new(socket: TcpSocket<'d>) -> Self {
        Self {
            socket,
            rx: Vec::with_capacity(4096),
            tx: Vec::with_capacity(2048),
            mask_seed: 0x1234_5678,
            closed: false,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Connect and complete the HTTP upgrade. `host` must be an IPv4 literal.
    pub async fn connect(&mut self, host: &str, port: u16) -> Result<(), ()> {
        let ip = parse_ipv4(host);
        if self.socket.connect((ip, port)).await.is_err() {
            return Err(());
        }
        self.socket.set_timeout(Some(Duration::from_secs(10)));
        self.closed = false;
        self.handshake(host, port).await
    }

    async fn handshake(&mut self, host: &str, port: u16) -> Result<(), ()> {
        use core::fmt::Write as _;
        let mut req = alloc::string::String::new();
        let _ = write!(
            req,
            "GET /ws HTTP/1.1\r\nHost: {}:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            host, port
        );

        let mut off = 0usize;
        let body = req.as_bytes();
        while off < body.len() {
            match self.socket.write(&body[off..]).await {
                Ok(0) => return Err(()),
                Ok(n) => off += n,
                Err(_) => return Err(()),
            }
        }
        if self.socket.flush().await.is_err() {
            return Err(());
        }

        let mut tmp = [0u8; 512];
        loop {
            if let Some(end) = find_subslice(&self.rx, b"\r\n\r\n") {
                if !contains_subslice(&self.rx[..end], b"101") {
                    return Err(());
                }
                self.rx.drain(..end + 4);
                return Ok(());
            }
            if self.rx.len() > 4096 {
                return Err(());
            }
            match self.socket.read(&mut tmp).await {
                Ok(0) => return Err(()),
                Ok(n) => self.rx.extend_from_slice(&tmp[..n]),
                Err(_) => return Err(()),
            }
        }
    }

    pub async fn send_text(&mut self, text: &str) -> bool {
        self.send_frame(0x1, text.as_bytes()).await
    }

    pub async fn send_binary(&mut self, data: &[u8]) -> bool {
        self.send_frame(0x2, data).await
    }

    pub async fn send_pong(&mut self, payload: &[u8]) -> bool {
        self.send_frame(0xA, payload).await
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> bool {
        let key = self.mask_seed.to_be_bytes();
        self.mask_seed = self.mask_seed.wrapping_add(1);

        self.tx.clear();
        self.tx.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            self.tx.push(0x80 | len as u8);
        } else if len < 65536 {
            self.tx.push(0x80 | 126);
            self.tx.push((len >> 8) as u8);
            self.tx.push(len as u8);
        } else {
            self.tx.push(0x80 | 127);
            self.tx.extend_from_slice(&(len as u64).to_be_bytes());
        }
        self.tx.extend_from_slice(&key);
        for (i, &b) in payload.iter().enumerate() {
            self.tx.push(b ^ key[i & 3]);
        }

        let data = &self.tx;
        let mut off = 0usize;
        while off < data.len() {
            match self.socket.write(&data[off..]).await {
                Ok(0) => return false,
                Ok(n) => off += n,
                Err(_) => return false,
            }
        }
        self.socket.flush().await.is_ok()
    }

    /// Non-blocking poll: read whatever arrived and return one parsed frame.
    pub async fn poll(&mut self) -> Option<Frame> {
        let mut tmp = [0u8; 1024];
        match with_timeout(Duration::from_millis(0), self.socket.read(&mut tmp)).await {
            Ok(Ok(n)) => {
                if n > 0 {
                    self.rx.extend_from_slice(&tmp[..n]);
                } else {
                    self.closed = true;
                }
            }
            Ok(Err(_)) => self.closed = true,
            Err(_) => {}
        }
        self.try_parse()
    }

    fn try_parse(&mut self) -> Option<Frame> {
        if self.rx.len() < 2 {
            return None;
        }
        let b0 = self.rx[0];
        let b1 = self.rx[1];
        let opcode = b0 & 0x0F;
        let masked = (b1 & 0x80) != 0;
        let mut len = (b1 & 0x7F) as usize;
        let mut idx = 2usize;

        if len == 126 {
            if self.rx.len() < 4 {
                return None;
            }
            len = ((self.rx[2] as usize) << 8) | (self.rx[3] as usize);
            idx = 4;
        } else if len == 127 {
            if self.rx.len() < 10 {
                return None;
            }
            let mut l = 0u64;
            for i in 0..8 {
                l = (l << 8) | (self.rx[2 + i] as u64);
            }
            len = l as usize;
            idx = 10;
        }

        let mut mask = [0u8; 4];
        if masked {
            if self.rx.len() < idx + 4 {
                return None;
            }
            mask.copy_from_slice(&self.rx[idx..idx + 4]);
            idx += 4;
        }

        if self.rx.len() < idx + len {
            return None;
        }

        let mut payload = Vec::with_capacity(len);
        for i in 0..len {
            let b = self.rx[idx + i];
            payload.push(if masked { b ^ mask[i & 3] } else { b });
        }
        self.rx.drain(..idx + len);

        Some(match opcode {
            0x1 => Frame::Text(payload),
            0x2 => Frame::Binary(payload),
            0x8 => {
                self.closed = true;
                Frame::Close
            }
            0x9 => Frame::Ping(payload),
            0xA => Frame::Pong,
            _ => Frame::Binary(payload),
        })
    }
}

fn parse_ipv4(s: &str) -> IpAddress {
    let mut o = [0u8; 4];
    let mut i = 0usize;
    for part in s.split('.') {
        if i < 4 {
            if let Ok(v) = part.parse::<u8>() {
                o[i] = v;
            }
            i += 1;
        }
    }
    IpAddress::Ipv4(Ipv4Address::new(o[0], o[1], o[2], o[3]))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}
