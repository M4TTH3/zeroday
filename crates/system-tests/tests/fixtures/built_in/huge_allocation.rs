use byteorder::{BigEndian, ReadBytesExt};
use std::io::Read;

pub fn read_names(mut file: impl Read) -> io::Result<Vec<String>> {
    let count = file.read_u32::<BigEndian>()?; // route: huge-allocation
    let mut names = Vec::with_capacity(count as usize); // expect: huge-allocation
    for _ in 0..count {
        names.push(read_name(&mut file)?);
    }
    Ok(names)
}

pub fn read_sizes(mut file: impl Read) -> io::Result<Vec<u64>> {
    let count = file.read_u32::<BigEndian>()?;
    if count > 1000 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut sizes = Vec::with_capacity(count as usize);
    for _ in 0..count {
        sizes.push(file.read_u64::<BigEndian>()?);
    }
    Ok(sizes)
}
