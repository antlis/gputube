//! Map container byte ranges to SABR time cursors without scanning media payloads.
#[derive(Clone, Debug)]
pub struct Index {
    pub entries: Vec<(u64, u64)>, // byte offset, presentation time in ms
    pub size: u64,
    pub webm: bool,
}

impl Index {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let index = if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
            webm(bytes)?
        } else {
            mp4(bytes)?
        };
        let entries = &index.entries;
        if entries.first()?.0 == 0
            || entries.first()?.0 > bytes.len() as u64
            || entries.last()?.0 >= index.size
            || index.size > i64::MAX as u64
            || entries
                .windows(2)
                .any(|p| p[0].0 >= p[1].0 || p[0].1 >= p[1].1)
        {
            return None;
        }
        Some(index)
    }

    pub fn range(&self, n: usize) -> std::ops::Range<u64> {
        self.entries[n].0..self.entries.get(n + 1).map_or(self.size, |e| e.0)
    }
}

fn uint(bytes: &[u8]) -> Option<u64> {
    (1..=8)
        .contains(&bytes.len())
        .then(|| bytes.iter().fold(0, |acc, &b| (acc << 8) | u64::from(b)))
}

fn take(input: &mut &[u8], n: usize) -> Option<u64> {
    let (a, b) = input.split_at_checked(n)?;
    *input = b;
    uint(a)
}

fn mp4(bytes: &[u8]) -> Option<Index> {
    let mut rest = bytes;
    loop {
        let mut header = rest;
        let len = take(&mut header, 4)?;
        let kind = take(&mut header, 4)?;
        let size = if len == 1 { take(&mut header, 8)? } else { len };
        let (block, next) = rest.split_at_checked(usize::try_from(size).ok()?)?;
        let mut data = block.get(rest.len() - header.len()..)?;
        rest = next;
        if kind != 0x73696478 {
            continue;
        } // sidx
        let width = match take(&mut data, 4)? >> 24 {
            0 => 4,
            1 => 8,
            _ => return None,
        };
        take(&mut data, 4)?; // reference id
        let scale = take(&mut data, 4)?;
        let mut pts = take(&mut data, width)?;
        let mut offset =
            ((bytes.len() - rest.len()) as u64).checked_add(take(&mut data, width)?)?;
        let count = take(&mut data, 4)? & 0xffff;
        let mut entries = Vec::new();
        for _ in 0..count {
            let length = take(&mut data, 4)?;
            if length >> 31 != 0 {
                return None;
            } // hierarchical reference
            entries.push((offset, pts.checked_mul(1000)?.checked_div(scale)?));
            offset = offset.checked_add(length)?;
            pts = pts.checked_add(take(&mut data, 4)?)?;
            take(&mut data, 4)?;
        }
        return Some(Index {
            entries,
            size: offset,
            webm: false,
        });
    }
}

fn element(data: &mut &[u8]) -> Option<(u64, u64)> {
    let id_len = data.first()?.leading_zeros() + 1;
    if id_len > 4 {
        return None;
    }
    let id = take(data, id_len as usize)?;
    let len = data.first()?.leading_zeros() + 1;
    if len > 8 {
        return None;
    }
    let mask = (1u64 << (7 * len)) - 1;
    let size = take(data, len as usize)? & mask;
    (size != mask).then_some((id, size))
}

fn child(mut data: &[u8], wanted: u64) -> Option<&[u8]> {
    loop {
        let (id, size) = element(&mut data)?;
        let (item, next) = data.split_at_checked(usize::try_from(size).ok()?)?;
        if id == wanted {
            return Some(item);
        }
        data = next;
    }
}

fn webm(bytes: &[u8]) -> Option<Index> {
    let mut rest = bytes;
    let (_, header) = element(&mut rest)?;
    rest = rest.get(usize::try_from(header).ok()?..)?;
    let (segment, len) = element(&mut rest)?;
    if segment != 0x18538067 {
        return None;
    }
    let base = (bytes.len() - rest.len()) as u64;
    let scale = child(child(rest, 0x1549a966)?, 0x2ad7b1).map_or(Some(1_000_000), uint)?;
    let mut cues = child(rest, 0x1c53bb6b)?;
    let mut entries = Vec::new();
    while !cues.is_empty() {
        let (id, len) = element(&mut cues)?;
        let (item, next) = cues.split_at_checked(usize::try_from(len).ok()?)?;
        cues = next;
        if id != 0xbb {
            continue;
        }
        let time = uint(child(item, 0xb3)?)?.checked_mul(scale)? / 1_000_000;
        let offset = uint(child(child(item, 0xb7)?, 0xf1)?)?;
        entries.push((base.checked_add(offset)?, time));
    }
    Some(Index {
        entries,
        size: base.checked_add(len)?,
        webm: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_truncated_or_nested_sidx() {
        let mut b = Vec::new();
        for field in [
            56u32, 0x73696478, 0, 1, 1000, 0, 0, 2, 100, 2000, 0, 200, 1500, 0,
        ] {
            b.extend(field.to_be_bytes());
        }
        for i in 0..b.len() {
            assert!(Index::parse(&b[..i]).is_none());
        }
        let index = Index::parse(&b).unwrap();
        assert_eq!(index.range(0), 56..156);
        assert_eq!(index.range(1), 156..356);
        assert_eq!(index.entries[1].1, 2000);
        b[32] |= 128;
        assert!(Index::parse(&b).is_none());
    }
    #[test]
    fn rejects_unknown_size_and_invalid_ebml() {
        for first in 0..=255 {
            let data = [0x1a, 0x45, 0xdf, 0xa3, first, 0x18, 0x53, 0x80, 0x67, 0xff];
            assert!(Index::parse(&data).is_none());
        }
    }
}
