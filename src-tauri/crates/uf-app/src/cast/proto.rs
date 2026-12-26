// 1.3 Cast: CastMessage (Protobuf von Hand, nur die Felder der Cast-Verbindung) mit 4-Byte-Länge davor (Big Endian).
//   1 protocol_version (varint, 0 = CASTV2_1_0)  2 source_id  3 destination_id  4 namespace
//   5 payload_type (varint, 0 = Text)  6 payload_utf8  7 payload_binary (wird überlesen)
pub const NS_CONN: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
/// Standard-Medienempfänger von Google (Fotos, Videos, ohne eigene Empfänger-App)
pub const DEFAULT_APP: &str = "CC1AD845";
/// größte Nachricht, die wir annehmen (Cast erlaubt 64 KB)
pub const MAX_MSG: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Msg {
    pub source: String,
    pub dest: String,
    pub ns: String,
    pub payload: String,
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn field_str(out: &mut Vec<u8>, field: u8, s: &str) {
    out.push(field << 3 | 2);
    varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Nachricht mit Längenpräfix (fertig zum Senden)
pub fn encode(m: &Msg) -> Vec<u8> {
    let mut b = Vec::with_capacity(m.payload.len() + 128);
    b.push(1 << 3);
    varint(&mut b, 0);
    field_str(&mut b, 2, &m.source);
    field_str(&mut b, 3, &m.dest);
    field_str(&mut b, 4, &m.ns);
    b.push(5 << 3);
    varint(&mut b, 0);
    field_str(&mut b, 6, &m.payload);
    let mut out = (b.len() as u32).to_be_bytes().to_vec();
    out.extend(b);
    out
}

fn read_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*i)?;
        *i += 1;
        v |= ((x & 0x7f) as u64) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// eine Nachricht ohne Längenpräfix lesen
pub fn decode(b: &[u8]) -> Option<Msg> {
    let mut m = Msg::default();
    let mut i = 0;
    while i < b.len() {
        let key = read_varint(b, &mut i)?;
        let (field, wire) = (key >> 3, key & 7);
        match wire {
            0 => {
                read_varint(b, &mut i)?;
            }
            2 => {
                let n = read_varint(b, &mut i)? as usize;
                let v = b.get(i..i.checked_add(n)?)?;
                i += n;
                let s = || String::from_utf8_lossy(v).into_owned();
                match field {
                    2 => m.source = s(),
                    3 => m.dest = s(),
                    4 => m.ns = s(),
                    6 => m.payload = s(),
                    _ => {}
                }
            }
            // 64/32 Bit: kommen in CastMessage nicht vor, der Vollständigkeit halber überspringen
            1 => i += 8,
            5 => i += 4,
            _ => return None,
        }
    }
    (i == b.len()).then_some(m)
}

/// vollständige Nachrichten vorne aus dem Puffer nehmen. Err = kaputter Strom (zu groß / nicht lesbar).
pub fn take_frames(buf: &mut Vec<u8>) -> Result<Vec<Msg>, String> {
    let mut out = vec![];
    loop {
        if buf.len() < 4 {
            return Ok(out);
        }
        let n = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        if n > MAX_MSG {
            return Err(format!("Cast-Nachricht zu groß ({n} Bytes)"));
        }
        if buf.len() < 4 + n {
            return Ok(out);
        }
        let m = decode(&buf[4..4 + n]).ok_or("Cast-Nachricht nicht lesbar")?;
        buf.drain(..4 + n);
        out.push(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_split() {
        let m = Msg { source: "sender-0".into(), dest: "receiver-0".into(), ns: NS_RECEIVER.into(), payload: "{\"type\":\"GET_STATUS\",\"requestId\":1}".into() };
        let long = Msg { payload: "ä".repeat(300), ..m.clone() };
        let mut stream = encode(&m);
        stream.extend(encode(&long));
        // in zwei Teilen ankommen: erst nur die erste Nachricht + ein Stück der zweiten
        let mut buf = stream[..stream.len() - 10].to_vec();
        assert_eq!(take_frames(&mut buf).unwrap(), vec![m.clone()]);
        buf.extend(&stream[stream.len() - 10..]);
        assert_eq!(take_frames(&mut buf).unwrap(), vec![long]);
        assert!(buf.is_empty());
    }

    #[test]
    fn rejects_garbage() {
        let mut buf = vec![0xff, 0xff, 0xff, 0xff, 1];
        assert!(take_frames(&mut buf).is_err());
        assert!(decode(&[0x12, 0x05, b'a']).is_none());
    }
}
