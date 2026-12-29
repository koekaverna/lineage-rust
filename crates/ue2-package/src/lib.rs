//! Unreal Engine 2 package tables (names, imports, exports) as used by Lineage 2.
//!
//! Input is an already-decrypted package (see `l2-crypto`). Every index is
//! validated while parsing, so the accessors below never panic.

use std::fmt;
use std::io::{Read, Seek, SeekFrom};

use ue2_core::{ReadError, Reader};

pub const TAG: u32 = 0x9E2A_83C1;

#[derive(Debug)]
pub enum Error {
    BadTag(u32),
    Read(ReadError),
    NameOutOfRange(i32),
    ObjectOutOfRange(i32),
    SerialOutOfRange { export: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadTag(tag) => write!(f, "not a UE2 package (tag {tag:#010x})"),
            Self::Read(e) => e.fmt(f),
            Self::NameOutOfRange(i) => write!(f, "name index {i} out of range"),
            Self::ObjectOutOfRange(i) => write!(f, "object reference {i} out of range"),
            Self::SerialOutOfRange { export } => write!(f, "export {export} data lies outside the package"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ReadError> for Error {
    fn from(error: ReadError) -> Self {
        Self::Read(error)
    }
}

/// Package-local object reference: 0 is none, negative an import, positive an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectRef {
    Null,
    Import(usize),
    Export(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub text: String,
    pub flags: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub class_package: usize,
    pub class_name: usize,
    pub outer: ObjectRef,
    pub name: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// `Null` means the export is itself a class.
    pub class: ObjectRef,
    pub super_class: ObjectRef,
    pub outer: ObjectRef,
    pub name: usize,
    pub flags: u32,
    pub serial_offset: usize,
    pub serial_size: usize,
}

/// Tables are private so every stored index stays valid; like slice indexing, the
/// accessors panic only on an `ObjectRef` or name index that did not come from this package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub version: u16,
    pub licensee: u16,
    pub flags: u32,
    names: Vec<Name>,
    imports: Vec<Import>,
    exports: Vec<Export>,
}

trait IndexRead {
    fn seek(&mut self, position: usize) -> Result<(), ReadError>;
    fn u16(&mut self) -> Result<u16, ReadError>;
    fn u32(&mut self) -> Result<u32, ReadError>;
    fn i32(&mut self) -> Result<i32, ReadError>;
    fn compact(&mut self) -> Result<i32, ReadError>;
    fn string(&mut self) -> Result<String, ReadError>;
}

impl IndexRead for Reader<'_> {
    fn seek(&mut self, position: usize) -> Result<(), ReadError> { Reader::seek(self, position) }
    fn u16(&mut self) -> Result<u16, ReadError> { Reader::u16(self) }
    fn u32(&mut self) -> Result<u32, ReadError> { Reader::u32(self) }
    fn i32(&mut self) -> Result<i32, ReadError> { Reader::i32(self) }
    fn compact(&mut self) -> Result<i32, ReadError> { Reader::compact(self) }
    fn string(&mut self) -> Result<String, ReadError> { Reader::string(self) }
}

struct StreamIndex<R> {
    input: R,
    position: usize,
    size: usize,
    scratch: Vec<u8>,
}

impl<R: Read + Seek> StreamIndex<R> {
    fn read_fixed<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        if self.size.saturating_sub(self.position) < N {
            return Err(ReadError::UnexpectedEof(self.position));
        }
        let mut buf = [0u8; N];
        self.input.read_exact(&mut buf).map_err(|_| ReadError::UnexpectedEof(self.position))?;
        self.position += N;
        Ok(buf)
    }

    fn read_compact_with_bytes(&mut self) -> Result<(i32, [u8; 5], usize), ReadError> {
        let mut buf = [0u8; 5];
        let mut len = 0;
        loop {
            if len >= buf.len() || self.size.saturating_sub(self.position) <= len {
                break;
            }
            let mut byte = [0];
            self.input.read_exact(&mut byte).map_err(|_| ReadError::UnexpectedEof(self.position + len))?;
            buf[len] = byte[0];
            len += 1;
            let mut reader = ue2_core::ByteWindow { data: &buf[..len], base: self.position }.reader();
            match reader.compact() {
                Ok(value) => {
                    self.position = reader.pos();
                    return Ok((value, buf, len));
                }
                Err(ReadError::UnexpectedEof(_)) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(ReadError::UnexpectedEof(self.position + len))
    }

    fn read_string(&mut self) -> Result<String, ReadError> {
        let start = self.position;
        let (len, header, header_len) = self.read_compact_with_bytes()?;
        let byte_count = if len < 0 {
            (len.unsigned_abs() as usize).checked_mul(2).ok_or(ReadError::UnexpectedEof(start))?
        } else {
            len as usize
        };
        if self.size.saturating_sub(self.position) < byte_count {
            return Err(ReadError::UnexpectedEof(self.position));
        }
        let total = header_len.checked_add(byte_count).ok_or(ReadError::UnexpectedEof(start))?;
        self.scratch.clear();
        self.scratch.resize(total, 0);
        self.scratch[..header_len].copy_from_slice(&header[..header_len]);
        self.input.read_exact(&mut self.scratch[header_len..]).map_err(|_| ReadError::UnexpectedEof(self.position))?;
        let mut reader = ue2_core::ByteWindow { data: &self.scratch, base: start }.reader();
        let value = reader.string()?;
        self.position = reader.pos();
        Ok(value)
    }
}

impl<R: Read + Seek> IndexRead for StreamIndex<R> {
    fn seek(&mut self, position: usize) -> Result<(), ReadError> {
        if position > self.size { return Err(ReadError::UnexpectedEof(position)); }
        self.input.seek(SeekFrom::Start(position as u64)).map_err(|_| ReadError::UnexpectedEof(position))?;
        self.position = position;
        Ok(())
    }
    fn u16(&mut self) -> Result<u16, ReadError> { Ok(u16::from_le_bytes(self.read_fixed()?)) }
    fn u32(&mut self) -> Result<u32, ReadError> { Ok(u32::from_le_bytes(self.read_fixed()?)) }
    fn i32(&mut self) -> Result<i32, ReadError> { Ok(i32::from_le_bytes(self.read_fixed()?)) }
    fn compact(&mut self) -> Result<i32, ReadError> { Ok(self.read_compact_with_bytes()?.0) }
    fn string(&mut self) -> Result<String, ReadError> { self.read_string() }
}

impl Package {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        Self::read_index(&mut Reader::at(data, 0), data.len())
    }

    pub fn read(input: impl Read + Seek, size: usize) -> Result<Self, Error> {
        Self::read_index(&mut StreamIndex { input, position: 0, size, scratch: Vec::new() }, size)
    }

    fn read_index(r: &mut impl IndexRead, size: usize) -> Result<Self, Error> {
        r.seek(0)?;
        let tag = r.u32()?;
        if tag != TAG {
            return Err(Error::BadTag(tag));
        }
        let version = r.u16()?;
        let licensee = r.u16()?;
        let flags = r.u32()?;
        let name_count = r.u32()?;
        let name_offset = r.u32()? as usize;
        let export_count = r.u32()?;
        let export_offset = r.u32()? as usize;
        let import_count = r.u32()?;
        let import_offset = r.u32()? as usize;

        r.seek(name_offset)?;
        let names = (0..name_count)
            .map(|_| Ok(Name { text: r.string()?, flags: r.u32()? }))
            .collect::<Result<Vec<_>, Error>>()?;

        let name = |raw: i32| name_index(raw, names.len());
        let object = |raw: i32| object_ref(raw, import_count as usize, export_count as usize);

        r.seek(import_offset)?;
        let imports = (0..import_count)
            .map(|_| {
                Ok(Import {
                    class_package: name(r.compact()?)?,
                    class_name: name(r.compact()?)?,
                    outer: object(r.i32()?)?,
                    name: name(r.compact()?)?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;

        r.seek(export_offset)?;
        let exports = (0..export_count as usize)
            .map(|index| {
                let class = object(r.compact()?)?;
                let super_class = object(r.compact()?)?;
                let outer = object(r.i32()?)?;
                let name = name(r.compact()?)?;
                let flags = r.u32()?;
                let raw_size = r.compact()?;
                let raw_offset = if raw_size != 0 { r.compact()? } else { 0 };
                // Custom packers leave the odd entry with negative values; the engine
                // could never load those, so they are exports without data.
                let (serial_size, serial_offset) = match (usize::try_from(raw_size), usize::try_from(raw_offset)) {
                    (Ok(size), Ok(offset)) => (size, offset),
                    _ => (0, 0),
                };
                if serial_offset.checked_add(serial_size).is_none_or(|end| end > size) {
                    return Err(Error::SerialOutOfRange { export: index });
                }
                Ok(Export { class, super_class, outer, name, flags, serial_offset, serial_size })
            })
            .collect::<Result<Vec<_>, Error>>()?;

        Ok(Self { version, licensee, flags, names, imports, exports })
    }

    /// Resolves a name index read from export data.
    pub fn name_at(&self, raw: i32) -> Result<&str, Error> {
        Ok(self.name(name_index(raw, self.names.len())?))
    }

    /// Resolves an object reference read from export data.
    pub fn object_at(&self, raw: i32) -> Result<ObjectRef, Error> {
        object_ref(raw, self.imports.len(), self.exports.len())
    }

    pub fn names(&self) -> &[Name] {
        &self.names
    }

    pub fn imports(&self) -> &[Import] {
        &self.imports
    }

    pub fn exports(&self) -> &[Export] {
        &self.exports
    }

    #[expect(clippy::indexing_slicing, reason = "indices come from `parse`, which validates them")]
    pub fn name(&self, index: usize) -> &str {
        &self.names[index].text
    }

    #[expect(clippy::indexing_slicing, reason = "indices come from `parse`, which validates them")]
    pub fn object_name(&self, object: ObjectRef) -> &str {
        match object {
            ObjectRef::Null => "None",
            ObjectRef::Import(i) => self.name(self.imports[i].name),
            ObjectRef::Export(i) => self.name(self.exports[i].name),
        }
    }

    #[expect(clippy::indexing_slicing, reason = "indices come from `parse`, which validates them")]
    pub fn outer(&self, object: ObjectRef) -> ObjectRef {
        match object {
            ObjectRef::Null => ObjectRef::Null,
            ObjectRef::Import(i) => self.imports[i].outer,
            ObjectRef::Export(i) => self.exports[i].outer,
        }
    }

    pub fn class_name(&self, export: &Export) -> &str {
        match export.class {
            ObjectRef::Null => "Class",
            class => self.object_name(class),
        }
    }

    /// Dotted path through the outer chain, e.g. `Group.Object`.
    pub fn object_path(&self, object: ObjectRef) -> String {
        let mut parts = Vec::new();
        let mut current = object;
        // Bounded so a corrupt outer cycle cannot loop forever.
        while current != ObjectRef::Null && parts.len() < 64 {
            parts.push(self.object_name(current));
            current = self.outer(current);
        }
        parts.reverse();
        parts.join(".")
    }
}
fn name_index(raw: i32, count: usize) -> Result<usize, Error> {
    usize::try_from(raw).ok().filter(|&index| index < count).ok_or(Error::NameOutOfRange(raw))
}

fn object_ref(raw: i32, imports: usize, exports: usize) -> Result<ObjectRef, Error> {
    if raw == 0 {
        return Ok(ObjectRef::Null);
    }
    let index = raw.unsigned_abs() as usize - 1;
    let (count, reference): (usize, fn(usize) -> ObjectRef) =
        if raw < 0 { (imports, ObjectRef::Import) } else { (exports, ObjectRef::Export) };
    if index >= count {
        return Err(Error::ObjectOutOfRange(raw));
    }
    Ok(reference(index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn synthetic_package(name_count: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&TAG.to_le_bytes());
        buf.extend_from_slice(&123u16.to_le_bytes()); // version
        buf.extend_from_slice(&0u16.to_le_bytes()); // licensee
        buf.extend_from_slice(&0u32.to_le_bytes()); // flags
        buf.extend_from_slice(&name_count.to_le_bytes());
        let name_offset_pos = buf.len();
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // export_count
        buf.extend_from_slice(&0u32.to_le_bytes()); // export_offset
        buf.extend_from_slice(&0u32.to_le_bytes()); // import_count
        buf.extend_from_slice(&0u32.to_le_bytes()); // import_offset
        let name_offset = buf.len() as u32;
        buf[name_offset_pos..name_offset_pos + 4].copy_from_slice(&name_offset.to_le_bytes());
        for i in 0..name_count {
            let s = format!("L2_Texture_Entry_{i:05}\0");
            buf.push(s.len() as u8);
            buf.extend_from_slice(s.as_bytes());
            buf.extend_from_slice(&0x00070010u32.to_le_bytes());
        }
        buf
    }

    #[test]
    fn stream_index_matches_parse() {
        let data = synthetic_package(256);
        let parsed = Package::parse(&data).unwrap();
        let streamed = Package::read(Cursor::new(&data), data.len()).unwrap();
        assert_eq!(parsed.names.len(), streamed.names.len());
        assert_eq!(parsed.names[0].text, streamed.names[0].text);
        assert_eq!(parsed.names[255].text, streamed.names[255].text);
    }

    #[test]
    fn stream_index_rejects_huge_negative_string_length_without_panic() {
        // Compact encoding of -0x4000_0000 (extreme negative length) must return Err, never panic.
        let data = [0xC0u8, 0x80, 0x80, 0x80, 0x10];
        let mut index = StreamIndex { input: Cursor::new(&data), position: 0, size: data.len(), scratch: Vec::new() };
        assert!(index.string().is_err());
    }

    #[test]
    #[ignore]
    fn bench_stream_index() {
        let data = synthetic_package(20_000);
        let rounds = 50usize;
        let t0 = std::time::Instant::now();
        for _ in 0..rounds {
            let pkg = Package::read(Cursor::new(&data), data.len()).unwrap();
            assert_eq!(pkg.names.len(), 20_000);
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / rounds as f64;
        eprintln!("[bench_stream_index] {ms:.3} ms/parse (20k names)");
    }
}
