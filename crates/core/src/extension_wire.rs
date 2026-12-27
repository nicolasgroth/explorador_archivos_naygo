// Naygo — mensaje acotado que recibe el proceso aislado de una extensión.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Cabecera `NGX1`, handle del archivo (`u64`), largo del pedido y del módulo (`u32`), y después
//! ambos bloques. Todo en little-endian. La respuesta usa [`crate::preview_wire`].

use crate::preview_wire::{invalid, read_bytes, read_u32, REQUEST_MAX};
use std::io::{self, Read, Write};

pub const MODULE_MAX: usize = 8 * 1024 * 1024;
const MAGIC: &[u8; 4] = b"NGX1";

#[derive(Debug, PartialEq)]
pub struct Frame {
    /// Valor del handle ya heredado por el proceso; solo tiene sentido dentro de él.
    pub file_handle: u64,
    pub request: Vec<u8>,
    pub module: Vec<u8>,
}

fn check(request: usize, module: usize) -> io::Result<()> {
    if request == 0 || request > REQUEST_MAX || module == 0 || module > MODULE_MAX {
        return Err(invalid());
    }
    Ok(())
}

pub fn write(writer: &mut impl Write, frame: &Frame) -> io::Result<()> {
    check(frame.request.len(), frame.module.len())?;
    writer.write_all(MAGIC)?;
    writer.write_all(&frame.file_handle.to_le_bytes())?;
    writer.write_all(&(frame.request.len() as u32).to_le_bytes())?;
    writer.write_all(&(frame.module.len() as u32).to_le_bytes())?;
    writer.write_all(&frame.request)?;
    writer.write_all(&frame.module)?;
    writer.flush()
}

pub fn read(reader: &mut impl Read) -> io::Result<Frame> {
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(invalid());
    }
    let mut file_handle = [0; 8];
    reader.read_exact(&mut file_handle)?;
    let request = read_u32(reader)? as usize;
    let module = read_u32(reader)? as usize;
    check(request, module)?;
    Ok(Frame {
        file_handle: u64::from_le_bytes(file_handle),
        request: read_bytes(reader, request)?,
        module: read_bytes(reader, module)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(request: usize, module: usize) -> Frame {
        Frame {
            file_handle: u64::MAX - 7,
            request: vec![3; request],
            module: vec![9; module],
        }
    }

    fn header(magic: &[u8; 4], request: u32, module: u32) -> Vec<u8> {
        let mut bytes = magic.to_vec();
        bytes.extend(44u64.to_le_bytes());
        bytes.extend(request.to_le_bytes());
        bytes.extend(module.to_le_bytes());
        bytes
    }

    /// El rechazo debe salir de la cabecera, sin pedir ni un byte del cuerpo.
    fn rejected_by_header(bytes: &[u8]) {
        struct HeaderOnly<'a>(&'a [u8]);
        impl Read for HeaderOnly<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                assert!(!self.0.is_empty(), "se leyó más allá de la cabecera");
                self.0.read(out)
            }
        }
        let error = read(&mut HeaderOnly(bytes)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn round_trip_and_truncation() {
        let sent = frame(5, 300);
        let mut bytes = Vec::new();
        write(&mut bytes, &sent).unwrap();
        assert_eq!(read(&mut bytes.as_slice()).unwrap(), sent);
        for end in 0..bytes.len() {
            let error = read(&mut &bytes[..end]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof, "hasta {end}");
        }
    }

    #[test]
    fn accepts_the_exact_limits() {
        let sent = frame(REQUEST_MAX, MODULE_MAX);
        let mut bytes = Vec::new();
        write(&mut bytes, &sent).unwrap();
        assert!(read(&mut bytes.as_slice()).unwrap() == sent);
    }

    #[test]
    fn rejects_other_header() {
        for magic in [b"NGP1", b"NGX2", b"\0\0\0\0"] {
            let mut bytes = header(magic, 1, 1);
            bytes.extend([1, 1]);
            let error = read(&mut bytes.as_slice()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn rejects_empty_or_oversized_blocks_from_the_header() {
        for (request, module) in [
            (0, 1),
            (1, 0),
            (REQUEST_MAX as u32 + 1, 1),
            (1, MODULE_MAX as u32 + 1),
            (u32::MAX, 1),
            (1, u32::MAX),
        ] {
            rejected_by_header(&header(MAGIC, request, module));
        }
    }

    #[test]
    fn does_not_write_what_it_would_reject() {
        for (request, module) in [(0, 1), (1, 0), (REQUEST_MAX + 1, 1), (1, MODULE_MAX + 1)] {
            let mut bytes = Vec::new();
            let error = write(&mut bytes, &frame(request, module)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(bytes.is_empty());
        }
    }
}
