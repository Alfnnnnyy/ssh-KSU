use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WS_PAYLOAD: usize = 8 * 1024 * 1024;

fn url_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    bytes.push(b);
                    i += 3;
                    continue;
                }
            }
        } else if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
            continue;
        }
        bytes.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn valid_ws_target(target: &str) -> bool {
    if target.is_empty()
        || target
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return false;
    }
    let (host, port_s) = if let Some(rest) = target.strip_prefix('[') {
        let Some((h, p)) = rest.split_once("]:") else {
            return false;
        };
        if h.is_empty()
            || !h
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
        {
            return false;
        }
        (h, p)
    } else {
        let Some((h, p)) = target.rsplit_once(':') else {
            return false;
        };
        if h.is_empty()
            || !h
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return false;
        }
        (h, p)
    };
    let _ = host;
    matches!(port_s.parse::<u16>(), Ok(p) if p >= 1)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

enum HandshakeResult {
    Ok(String, String),
    Forbidden,
    BadRequest,
}

fn parse_ws_handshake(
    reader: &mut BufReader<&mut TcpStream>,
    expected_token: Option<&str>,
) -> HandshakeResult {
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).is_err() {
        return HandshakeResult::BadRequest;
    }
    let Some(path) = req_line.split_whitespace().nth(1) else {
        return HandshakeResult::BadRequest;
    };
    let Some(query) = path.split('?').nth(1) else {
        return HandshakeResult::BadRequest;
    };

    let mut target_opt = None;
    let mut token_opt = None;
    for pair in query.split('&') {
        if let Some(v) = pair.strip_prefix("target=") {
            target_opt = Some(url_decode(v));
        } else if let Some(v) = pair.strip_prefix("token=") {
            token_opt = Some(url_decode(v));
        }
    }

    let mut ws_key = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return HandshakeResult::BadRequest;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                ws_key = Some(v.trim().to_string());
            }
        }
    }

    if let Some(exp) = expected_token {
        let provided = token_opt.as_deref().unwrap_or("");
        if !constant_time_eq(provided.as_bytes(), exp.as_bytes()) {
            return HandshakeResult::Forbidden;
        }
    }

    let Some(target) = target_opt else {
        return HandshakeResult::BadRequest;
    };
    if !valid_ws_target(&target) {
        return HandshakeResult::BadRequest;
    }
    let Some(key) = ws_key else {
        return HandshakeResult::BadRequest;
    };

    let concat = format!("{key}{WS_GUID}");
    let digest = crate::sha1::sha1(concat.as_bytes());
    let accept = crate::b64::encode(&digest);
    HandshakeResult::Ok(target, accept)
}

enum WsEvent {
    Data(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    Close,
}

fn read_raw_ws_frame<R: Read>(reader: &mut R) -> Option<(bool, u8, Vec<u8>)> {
    let mut hdr = [0u8; 2];
    reader.read_exact(&mut hdr).ok()?;
    let fin = (hdr[0] & 0x80) != 0;
    let opcode = hdr[0] & 0x0f;

    let masked = (hdr[1] & 0x80) != 0;
    let mut payload_len = (hdr[1] & 0x7f) as u64;

    if payload_len == 126 {
        let mut ext = [0u8; 2];
        reader.read_exact(&mut ext).ok()?;
        payload_len = u16::from_be_bytes(ext) as u64;
    } else if payload_len == 127 {
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).ok()?;
        payload_len = u64::from_be_bytes(ext);
    }

    if payload_len > MAX_WS_PAYLOAD as u64 {
        return None;
    }
    let len = payload_len as usize;

    let mask_key = if masked {
        let mut m = [0u8; 4];
        reader.read_exact(&mut m).ok()?;
        Some(m)
    } else {
        None
    };

    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).ok()?;

    if let Some(m) = mask_key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }

    Some((fin, opcode, payload))
}

fn read_ws_event<R: Read>(reader: &mut R, frag_buf: &mut Vec<u8>, in_frag: &mut bool) -> Option<WsEvent> {
    loop {
        let (fin, opcode, payload) = read_raw_ws_frame(reader)?;
        match opcode {
            0x08 => return Some(WsEvent::Close),
            0x09 => return Some(WsEvent::Ping(payload)),
            0x0A => return Some(WsEvent::Pong),
            0x01 | 0x02 => {
                if *in_frag {
                    return None;
                }
                if fin {
                    return Some(WsEvent::Data(payload));
                }
                frag_buf.clear();
                frag_buf.extend_from_slice(&payload);
                *in_frag = true;
            }
            0x00 => {
                if !*in_frag {
                    return None;
                }
                if frag_buf.len().saturating_add(payload.len()) > MAX_WS_PAYLOAD {
                    return None;
                }
                frag_buf.extend_from_slice(&payload);
                if fin {
                    *in_frag = false;
                    return Some(WsEvent::Data(std::mem::take(frag_buf)));
                }
            }
            _ => return None,
        }
    }
}

fn write_ws_frame(stream: &mut TcpStream, data: &[u8]) -> bool {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x82); // FIN + Binary frame
    let len = data.len();
    if len < 126 {
        hdr.push(len as u8);
    } else if len <= 0xffff {
        hdr.push(126);
        hdr.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(len as u64).to_be_bytes());
    }

    if stream.write_all(&hdr).is_err() {
        return false;
    }
    if stream.write_all(data).is_err() {
        return false;
    }
    stream.flush().is_ok()
}

fn write_ws_control(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> bool {
    let len = payload.len().min(125);
    let hdr = [0x80 | (opcode & 0x0f), len as u8];
    if stream.write_all(&hdr).is_err() {
        return false;
    }
    if len > 0 && stream.write_all(&payload[..len]).is_err() {
        return false;
    }
    stream.flush().is_ok()
}

fn handle_connection(mut client: TcpStream, expected_token: Option<&str>) {
    let _ = client.set_read_timeout(Some(Duration::from_secs(10)));
    let (target, accept) = {
        let mut reader = BufReader::new(&mut client);
        match parse_ws_handshake(&mut reader, expected_token) {
            HandshakeResult::Ok(t, a) => (t, a),
            HandshakeResult::Forbidden => {
                let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\nForbidden");
                return;
            }
            HandshakeResult::BadRequest => {
                let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\nBad Request");
                return;
            }
        }
    };

    let Ok(addrs) = target.to_socket_addrs() else {
        let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\nBad target address");
        return;
    };

    let mut tcp_target = None;
    for addr in addrs {
        if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
            tcp_target = Some(s);
            break;
        }
    }

    let Some(target_stream) = tcp_target else {
        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\nFailed to connect to target");
        return;
    };

    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if client.write_all(resp.as_bytes()).is_err() {
        return;
    }
    let _ = client.flush();

    let _ = client.set_read_timeout(None);
    let _ = target_stream.set_read_timeout(None);
    let _ = client.set_nodelay(true);
    let _ = target_stream.set_nodelay(true);

    let Ok(client_read) = client.try_clone() else {
        return;
    };
    let Ok(client_shutdown) = client.try_clone() else {
        return;
    };
    let client_write = Arc::new(Mutex::new(client));

    let Ok(target_read) = target_stream.try_clone() else {
        return;
    };
    let Ok(target_shutdown) = target_stream.try_clone() else {
        return;
    };
    let mut target_write = target_stream;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = Arc::clone(&stop);
    let client_write_c = Arc::clone(&client_write);
    let client_sd_c = client_shutdown;
    let target_sd_c = target_shutdown;

    // Thread 1: WebSocket -> Target TCP
    let h1 = thread::spawn(move || {
        let mut reader = BufReader::new(client_read);
        let mut frag_buf = Vec::new();
        let mut in_frag = false;
        while !stop_c.load(Ordering::Relaxed) {
            match read_ws_event(&mut reader, &mut frag_buf, &mut in_frag) {
                Some(WsEvent::Data(payload)) => {
                    if !payload.is_empty() && target_write.write_all(&payload).is_err() {
                        break;
                    }
                }
                Some(WsEvent::Ping(payload)) => {
                    if let Ok(mut cw) = client_write_c.lock() {
                        if !write_ws_control(&mut cw, 0x0A, &payload) {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                Some(WsEvent::Pong) => {}
                Some(WsEvent::Close) | None => {
                    if let Ok(mut cw) = client_write_c.lock() {
                        let _ = write_ws_control(&mut cw, 0x08, &[]);
                    }
                    break;
                }
            }
        }
        stop_c.store(true, Ordering::Relaxed);
        let _ = client_sd_c.shutdown(Shutdown::Both);
        let _ = target_sd_c.shutdown(Shutdown::Both);
    });

    // Thread 2: Target TCP -> WebSocket
    let stop_t = Arc::clone(&stop);
    let client_sd_t = client_write;
    let h2 = thread::spawn(move || {
        let mut t_stream = target_read;
        let mut buf = [0u8; 16384];
        while !stop_t.load(Ordering::Relaxed) {
            match t_stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut cw) = client_sd_t.lock() {
                        if !write_ws_frame(&mut cw, &buf[..n]) {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
        }
        stop_t.store(true, Ordering::Relaxed);
        if let Ok(cw) = client_sd_t.lock() {
            let _ = cw.shutdown(Shutdown::Both);
        }
        let _ = t_stream.shutdown(Shutdown::Both);
    });

    let _ = h1.join();
    let _ = h2.join();
}

pub fn run_wsproxy(port: u16, expected_token: Option<String>) -> Result<(), String> {
    let listener = TcpListener::bind(format!("127.0.0.1:{port}"))
        .map_err(|e| format!("failed to bind wsproxy on 127.0.0.1:{port}: {e}"))?;
    let token_arc = Arc::new(expected_token);
    println!("wsproxy_port={port}");
    println!("wsproxy_running=1");

    for stream in listener.incoming().flatten() {
        let tok = Arc::clone(&token_arc);
        thread::spawn(move || {
            handle_connection(stream, tok.as_deref());
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_url_decode_and_target_validation() {
        assert_eq!(url_decode("127.0.0.1%3A5555"), "127.0.0.1:5555");
        assert_eq!(url_decode("caf%C3%A9"), "café");
        assert_eq!(url_decode("a+b%20c"), "a b c");

        assert!(valid_ws_target("127.0.0.1:5555"));
        assert!(valid_ws_target("localhost:8080"));
        assert!(valid_ws_target("[::1]:5555"));
        assert!(!valid_ws_target(""));
        assert!(!valid_ws_target("127.0.0.1"));
        assert!(!valid_ws_target("127.0.0.1:0"));
        assert!(!valid_ws_target("127.0.0.1:65536"));
        assert!(!valid_ws_target("127.0.0.1:5555\r\n"));
        assert!(!valid_ws_target("bad host:5555"));
    }

    #[test]
    fn test_ws_handshake_rejects_bad_token_and_proxies_cleanly() {
        // Spin up a loopback echo server as target
        let echo_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        thread::spawn(move || {
            if let Ok((mut s, _)) = echo_listener.accept() {
                let mut buf = [0u8; 64];
                if let Ok(n) = s.read(&mut buf) {
                    let _ = s.write_all(&buf[..n]);
                }
            }
        });

        let ws_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_port = ws_listener.local_addr().unwrap().port();
        let token = "secret1234567890".to_string();
        let tok_srv = token.clone();
        thread::spawn(move || {
            for stream in ws_listener.incoming().flatten().take(2) {
                let t = tok_srv.clone();
                thread::spawn(move || handle_connection(stream, Some(&t)));
            }
        });

        // 1. Bad token -> 403 Forbidden
        let mut c1 = TcpStream::connect(format!("127.0.0.1:{ws_port}")).unwrap();
        let req1 = format!(
            "GET /?target=127.0.0.1:{echo_port}&token=wrong HTTP/1.1\r\n\
             Host: localhost\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        c1.write_all(req1.as_bytes()).unwrap();
        let mut resp1 = String::new();
        c1.read_to_string(&mut resp1).unwrap();
        assert!(resp1.starts_with("HTTP/1.1 403 Forbidden"));

        // 2. Valid token -> 101 Switching Protocols + echo
        let mut c2 = TcpStream::connect(format!("127.0.0.1:{ws_port}")).unwrap();
        let req2 = format!(
            "GET /?target=127.0.0.1:{echo_port}&token={token} HTTP/1.1\r\n\
             Host: localhost\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        c2.write_all(req2.as_bytes()).unwrap();
        let mut buf = [0u8; 256];
        let n = c2.read(&mut buf).unwrap();
        let hdr = String::from_utf8_lossy(&buf[..n]);
        assert!(hdr.starts_with("HTTP/1.1 101 Switching Protocols"));

        // Send masked binary frame "hi"
        let frame = [0x82, 0x82, 0x00, 0x00, 0x00, 0x00, b'h', b'i'];
        c2.write_all(&frame).unwrap();
        let mut out = [0u8; 4];
        c2.read_exact(&mut out).unwrap();
        assert_eq!(out, [0x82, 0x02, b'h', b'i']);
    }

    #[test]
    fn test_ws_frame_rejects_oversized_length() {
        let mut frame = vec![0x82, 0x7f];
        frame.extend_from_slice(&((MAX_WS_PAYLOAD as u64) + 1).to_be_bytes());
        let mut cur = Cursor::new(frame);
        let mut frag = Vec::new();
        let mut in_frag = false;
        assert!(read_ws_event(&mut cur, &mut frag, &mut in_frag).is_none());
    }
}
