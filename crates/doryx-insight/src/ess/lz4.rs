//! LZ4 block format (the body of an SE save with `compression = 2`): a decoder for a known
//! output size and a simple greedy encoder (hash of 4 bytes, 64 KiB window). The encoder's
//! output is valid LZ4 for any decoder; it is not byte-identical to ReSaver's (lz4-java).

/// Decodes an LZ4 block into exactly `out_len` bytes.
pub fn decompress(src: &[u8], out_len: usize) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::with_capacity(out_len);
    let mut i = 0usize;
    let read_len = |i: &mut usize, mut n: usize| -> Result<usize, String> {
        if n == 15 {
            loop {
                let b = *src.get(*i).ok_or("длина обрывается")?;
                *i += 1;
                n += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    while i < src.len() {
        let token = src[i];
        i += 1;
        let lit = read_len(&mut i, (token >> 4) as usize)?;
        let end = i.checked_add(lit).ok_or("литералы обрываются")?;
        if end > src.len() || out.len() + lit > out_len {
            return Err("литералы выходят за границы".into());
        }
        out.extend_from_slice(&src[i..end]);
        i = end;
        if i == src.len() {
            break;
        }
        if i + 2 > src.len() {
            return Err("смещение обрывается".into());
        }
        let off = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
        i += 2;
        if off == 0 || off > out.len() {
            return Err(format!("неверное смещение {off}"));
        }
        let mlen = read_len(&mut i, (token & 15) as usize)? + 4;
        if out.len() + mlen > out_len {
            return Err("совпадение выходит за границы".into());
        }
        let start = out.len() - off;
        if off >= mlen {
            out.extend_from_within(start..start + mlen);
        } else {
            for k in 0..mlen {
                let b = out[start + k];
                out.push(b);
            }
        }
    }
    if out.len() != out_len {
        return Err(format!("распаковано {} байт вместо {out_len}", out.len()));
    }
    Ok(out)
}

const MIN_MATCH: usize = 4;
const LAST_LITERALS: usize = 5;
const MF_LIMIT: usize = 12;
const HASH_BITS: u32 = 16;

fn put_len(out: &mut Vec<u8>, mut n: usize) {
    while n >= 255 {
        out.push(255);
        n -= 255;
    }
    out.push(n as u8);
}

fn sequence(out: &mut Vec<u8>, lits: &[u8], m: Option<(usize, usize)>) {
    let ll = lits.len();
    let ml = m.map(|(_, l)| l - MIN_MATCH).unwrap_or(0);
    let token = ((ll.min(15) as u8) << 4) | ml.min(15) as u8;
    out.push(token);
    if ll >= 15 {
        put_len(out, ll - 15);
    }
    out.extend_from_slice(lits);
    if let Some((off, _)) = m {
        out.extend_from_slice(&(off as u16).to_le_bytes());
        if ml >= 15 {
            put_len(out, ml - 15);
        }
    }
}

/// Encodes `src` as one LZ4 block.
pub fn compress(src: &[u8]) -> Vec<u8> {
    let n = src.len();
    let mut out = Vec::with_capacity(n / 2 + 16);
    if n < MF_LIMIT + 1 {
        sequence(&mut out, src, None);
        return out;
    }
    let read = |i: usize| u32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]);
    let hash = |v: u32| (v.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize;
    let mut table = vec![0u32; 1 << HASH_BITS];
    let limit = n - MF_LIMIT;
    let match_end = n - LAST_LITERALS;
    let (mut anchor, mut i) = (0usize, 0usize);
    while i < limit {
        let v = read(i);
        let h = hash(v);
        let cand = table[h] as usize;
        table[h] = (i + 1) as u32;
        if cand > 0 {
            let c = cand - 1;
            if i - c <= 65_535 && read(c) == v {
                let mut len = MIN_MATCH;
                while i + len < match_end && src[c + len] == src[i + len] {
                    len += 1;
                }
                sequence(&mut out, &src[anchor..i], Some((i - c, len)));
                i += len;
                anchor = i;
                continue;
            }
        }
        i += 1;
    }
    sequence(&mut out, &src[anchor..], None);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_garbage() {
        let mut data = Vec::new();
        for i in 0..200_000u32 {
            data.extend_from_slice(&(i % 977).to_le_bytes());
            if i % 13 == 0 {
                data.extend_from_slice(b"TESV_SAVEGAME papyrus string");
            }
        }
        data.extend_from_slice(&[7u8; 300]);
        for len in [0usize, 1, 5, 12, 13, 64, 1000, data.len()] {
            let src = &data[..len];
            let c = compress(src);
            assert_eq!(decompress(&c, len).unwrap(), src, "len {len}");
        }
        let c = compress(&data);
        assert!(c.len() < data.len() / 3, "compresses: {} -> {}", data.len(), c.len());
        // A hand-written block: literal "abcd", then match offset 4 length 8, then "xyz!".
        let block = [0x44, b'a', b'b', b'c', b'd', 4, 0, 0x40, b'x', b'y', b'z', b'!'];
        assert_eq!(decompress(&block, 16).unwrap(), b"abcdabcdabcdxyz!");
        assert!(decompress(&block, 15).is_err());
        assert!(decompress(&[0x14, b'a', 9, 0], 10).is_err(), "offset past the start");
    }
}
