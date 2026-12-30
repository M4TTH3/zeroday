use std::fs::File;
use std::io::{self, Read};
use std::slice;

pub fn read_block<R: Read>(reader: &mut R, len: usize) -> io::Result<Vec<u8>> {
    let mut block = Vec::with_capacity(len);
    unsafe { block.set_len(len) };
    reader.read_exact(&mut block)?; // expect: uninitialized-memory
    Ok(block)
}

pub fn read_words<R: Read>(reader: &mut R, count: usize) -> io::Result<Vec<u32>> {
    let mut words = Vec::<u32>::with_capacity(count);
    unsafe {
        reader.read_exact(slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, count * 4))?; // expect: uninitialized-memory
        words.set_len(count);
    }
    Ok(words)
}

pub fn read_text<R: Read>(reader: &mut R, len: usize) -> io::Result<Vec<u8>> {
    let mut text = Vec::with_capacity(len);
    text.resize(len, 0);
    reader.read_exact(&mut text)?;
    Ok(text)
}

/// We know that a file only writes to it.
pub fn read_header(file: &mut File) -> io::Result<Vec<u8>> {
    let mut header = Vec::with_capacity(64);
    unsafe { header.set_len(64) };
    file.read_exact(&mut header)?;
    Ok(header)
}
