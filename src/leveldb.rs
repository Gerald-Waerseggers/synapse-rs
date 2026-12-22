//! Reads the kind of database in which programs made with Chromium, such as Synapse, keep what they know.
//!
//! It only ever reads the files, also while the other program has them open. Of each entry it finds the newest version.

use std::collections::HashMap;
use std::path::Path;

use crate::bytes::Bytes;

/// The entries of a database, by their names.
pub type Entries = HashMap<Vec<u8>, Vec<u8>>;

/// An entry's number, which grows with each change, and its content if it was not deleted.
type Version = (u64, Option<Vec<u8>>);

pub fn read(folder: &Path) -> std::io::Result<Entries> {
    let mut newest: HashMap<Vec<u8>, Version> = HashMap::new();
    let mut note = |name: &[u8], number: u64, content: Option<&[u8]>| {
        if newest.get(name).is_none_or(|(known, _)| *known <= number) {
            newest.insert(name.to_vec(), (number, content.map(<[u8]>::to_vec)));
        }
    };
    for file in std::fs::read_dir(folder)? {
        let path = file?.path();
        match path.extension().and_then(|extension| extension.to_str()) {
            // A broken file must not hide what the others have.
            Some("ldb" | "sst") => _ = read_table(&std::fs::read(path)?, &mut note),
            Some("log") => read_log(&std::fs::read(path)?, &mut note),
            _ => {}
        }
    }
    Ok(newest.into_iter().filter_map(|(name, (_, content))| Some((name, content?))).collect())
}

/// A file with sorted entries: blocks of them, and at the end a block that says where the others are.
fn read_table(file: &[u8], note: &mut impl FnMut(&[u8], u64, Option<&[u8]>)) -> Option<()> {
    let mut end = Bytes(file.get(file.len().checked_sub(48)?..)?);
    // The first two numbers are about something that is not needed here.
    end.number()?;
    end.number()?;
    let index = block(file, end.count()?, end.count()?)?;
    entries(&index, |_, place| {
        let mut place = Bytes(place);
        let block = block(file, place.count()?, place.count()?)?;
        entries(&block, |key, content| {
            let (name, tail) = key.split_at_checked(key.len().checked_sub(8)?)?;
            let is_there = tail[0] == 1;
            note(name, Bytes(tail).fixed(8)? >> 8, is_there.then_some(content));
            Some(())
        })
    })
}

fn block(file: &[u8], start: usize, size: usize) -> Option<Vec<u8>> {
    let content = file.get(start..start.checked_add(size)?)?;
    match file.get(start + size)? {
        0 => Some(content.to_vec()),
        1 => unpack(content),
        _ => None,
    }
}

/// Goes through the entries of a block. Each name only has what differs from the one before.
fn entries(block: &[u8], mut each: impl FnMut(&[u8], &[u8]) -> Option<()>) -> Option<()> {
    let count = Bytes(block.get(block.len().checked_sub(4)?..)?).fixed(4)? as usize;
    let mut bytes = Bytes(block.get(..block.len().checked_sub(count.checked_mul(4)?.checked_add(4)?)?)?);
    let mut name = Vec::new();
    while !bytes.is_empty() {
        let (same, new, length) = (bytes.count()?, bytes.count()?, bytes.count()?);
        name.truncate(same);
        name.extend_from_slice(bytes.take(new)?);
        each(&name, bytes.take(length)?)?;
    }
    Some(())
}

/// Undoes the compression of Google's Snappy.
fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Bytes(packed);
    let size = bytes.count()?;
    let mut out: Vec<u8> = Vec::new();
    while !bytes.is_empty() {
        let tag = bytes.byte()?;
        let high = usize::from(tag >> 2);
        let (length, back) = match tag & 3 {
            0 => {
                let length = if high < 60 { high } else { bytes.fixed(high - 59)? as usize };
                out.extend_from_slice(bytes.take(length + 1)?);
                continue;
            }
            1 => ((high & 7) + 4, (high >> 3) << 8 | usize::from(bytes.byte()?)),
            2 => (high + 1, bytes.fixed(2)? as usize),
            _ => (high + 1, bytes.fixed(4)? as usize),
        };
        // The copy may overlap what it makes.
        for _ in 0..length {
            out.push(*out.get(out.len().checked_sub(back).filter(|_| back > 0)?)?);
        }
        if out.len() > size {
            return None;
        }
    }
    (out.len() == size).then_some(out)
}

/// The file with the newest changes, one after the other, cut up into blocks of 32 KB.
fn read_log(file: &[u8], note: &mut impl FnMut(&[u8], u64, Option<&[u8]>)) {
    let mut change = Vec::new();
    for block in file.chunks(0x8000) {
        let mut bytes = Bytes(block);
        // The checksum, the length, and whether it is a whole one (1) or the first, a middle or the last part of one.
        while let (Some(_), Some(length), Some(kind @ 1..=4)) = (bytes.take(4), bytes.fixed(2), bytes.byte()) {
            let Some(part) = bytes.take(length as usize) else { break };
            if kind <= 2 {
                change.clear();
            }
            change.extend_from_slice(part);
            if kind == 1 || kind == 4 {
                _ = read_change(&change, note);
            }
        }
    }
}

fn read_change(change: &[u8], note: &mut impl FnMut(&[u8], u64, Option<&[u8]>)) -> Option<()> {
    let mut bytes = Bytes(change);
    let first = bytes.fixed(8)?;
    let count = bytes.fixed(4)?;
    for number in first..first.checked_add(count)? {
        let is_there = bytes.byte()? == 1;
        let name = bytes.piece()?;
        note(name, number, if is_there { Some(bytes.piece()?) } else { None });
    }
    Some(())
}
