//! In-memory ZIP32 profile. Never create files, resolve paths, or follow links.
//! Require a complete, single-disk, contiguous archive with matching headers.
use super::{Error, MAX_BYTES, Result};
use std::collections::BTreeMap;

mod inflate;

const LOCAL: u32 = 0x04034b50;
const CENTRAL: u32 = 0x02014b50;
const END: u32 = 0x06054b50;
const BAD: Error = Error::Bad("Invalid or unsupported ZIP");

fn crc(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut n = i as u32;
            let mut bit = 0;
            while bit < 8 {
                n = if n & 1 != 0 {
                    (n >> 1) ^ 0xedb88320
                } else {
                    n >> 1
                };
                bit += 1;
            }
            t[i] = n;
            i += 1;
        }
        t
    };
    !data
        .iter()
        .fold(u32::MAX, |n, &b| TABLE[((n as u8) ^ b) as usize] ^ (n >> 8))
}
fn u16le(buf: &[u8], i: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(buf.get(i..i + 2).ok_or(BAD)?.try_into().map_err(|_| BAD)?) as usize)
}
fn u32le(buf: &[u8], i: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        buf.get(i..i + 4).ok_or(BAD)?.try_into().map_err(|_| BAD)?,
    ))
}
fn safe(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
#[derive(Default)]
pub(super) struct Archive {
    data: Vec<u8>,
    directory: Vec<u8>,
    entries: u16,
}
impl Archive {
    pub(super) fn add(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        if !safe(name) {
            return Err(BAD);
        }
        if self.data.len() + self.directory.len() + bytes.len() + 98 + name.len() * 2 > MAX_BYTES {
            return Err(Error::Size);
        }
        let pos = self.data.len() as u32;
        let size = bytes.len() as u32;
        let mut common = Vec::new();
        for n in [20u16, 0, 0, 0, 33] {
            common.extend(n.to_le_bytes());
        }
        for n in [crc(bytes), size, size] {
            common.extend(n.to_le_bytes());
        }
        common.extend((name.len() as u16).to_le_bytes());
        common.extend([0; 2]);
        self.data.extend(LOCAL.to_le_bytes());
        self.data.extend(&common);
        self.data.extend(name.as_bytes());
        self.data.extend(bytes);
        self.directory.extend(CENTRAL.to_le_bytes());
        self.directory.extend(20u16.to_le_bytes());
        self.directory.extend(common);
        self.directory.extend([0; 10]);
        self.directory.extend(pos.to_le_bytes());
        self.directory.extend(name.as_bytes());
        self.entries += 1;
        Ok(())
    }

    pub(super) fn finish(mut self) -> Vec<u8> {
        let pos = self.data.len() as u32;
        self.data.extend(&self.directory);
        self.data.extend(END.to_le_bytes());
        self.data.extend([0; 4]);
        self.data.extend(self.entries.to_le_bytes());
        self.data.extend(self.entries.to_le_bytes());
        self.data
            .extend((self.directory.len() as u32).to_le_bytes());
        self.data.extend(pos.to_le_bytes());
        self.data.extend([0; 2]);
        self.data
    }
}
pub(super) fn read(buf: &[u8], allowed: &[&str]) -> Result<BTreeMap<String, Vec<u8>>> {
    if buf.len() > MAX_BYTES {
        return Err(Error::Size);
    }
    let end = buf.len().checked_sub(22).ok_or(BAD)?;
    let count = u16le(buf, end + 10)?;
    let offset = u32le(buf, end + 16)? as usize;
    if u32le(buf, end)? != END
        || u32le(buf, end + 4)? != 0
        || u16le(buf, end + 8)? != count
        || count > allowed.len()
        || u16le(buf, end + 20)? != 0
        || offset > end
        || end - offset != u32le(buf, end + 12)? as usize
    {
        return Err(BAD);
    }
    let mut files = BTreeMap::new();
    let mut cursor = 0;
    let mut index = offset;
    let mut remaining = MAX_BYTES;
    for _ in 0..count {
        let record = buf.get(index..end).ok_or(BAD)?;
        let local = buf.get(cursor..offset).ok_or(BAD)?;
        if u32le(record, 0)? != CENTRAL
            || u32le(local, 0)? != LOCAL
            || u32le(record, 42)? as usize != cursor
            || u16le(record, 34)? != 0
            || u16le(record, 8)? & !0x800 != 0
            || record.get(6..30).ok_or(BAD)? != local.get(4..28).ok_or(BAD)?
        {
            return Err(BAD);
        }
        let len = u16le(record, 28)?;
        let name = record.get(46..46 + len).ok_or(BAD)?;
        if name != local.get(30..30 + len).ok_or(BAD)? {
            return Err(BAD);
        }
        let name = std::str::from_utf8(name).map_err(|_| BAD)?;
        if !safe(name) || !allowed.contains(&name) || files.contains_key(name) {
            return Err(BAD);
        }
        let size = u32le(record, 24)? as usize;
        remaining = remaining.checked_sub(size).ok_or(Error::Size)?;
        let start = 30 + len + u16le(local, 28)?;
        let stop = start.checked_add(u32le(record, 20)? as usize).ok_or(BAD)?;
        let data = local.get(start..stop).ok_or(BAD)?;
        let bytes = match u16le(record, 10)? {
            0 if data.len() == size => data.to_vec(),
            8 => inflate::decode(data, size).ok_or(BAD)?,
            _ => return Err(BAD),
        };
        if crc(&bytes) != u32le(record, 16)? {
            return Err(BAD);
        }
        files.insert(name.to_owned(), bytes);
        cursor += stop;
        index += 46 + len + u16le(record, 30)? + u16le(record, 32)?;
    }
    if index != end || cursor != offset {
        return Err(BAD);
    }
    Ok(files)
}
