// Naygo — mensaje acotado que recibe el proceso aislado de una extensión.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Cabecera `NGX1`, handle del archivo (`u64`), largo del pedido y del módulo (`u32`), y después
//! ambos bloques. Todo en little-endian. La respuesta usa [`crate::preview_wire`].
//!
//! Al tener el pedido completo, y antes de tocar el módulo, el hijo escribe `NGXR`. Sin ese aviso se
//! sabe que el módulo no alcanzó a ejecutarse; el módulo no puede evitarlo ni retirarlo.
//!
//! Si no hay respuesta, el hijo dice por qué con otra cabecera: `NGXF`, de quién es la falla (`u8`),
//! largo (`u32`) y el motivo en UTF-8. El módulo no elige la cabecera, así que no puede fabricar una
//! falla.

use crate::extensions::text::clean_line;
use crate::preview_wire::{self, invalid, read_bytes, read_u32, Response, REQUEST_MAX};
use std::io::{self, Read, Write};

pub const MODULE_MAX: usize = 8 * 1024 * 1024;
const MAGIC: &[u8; 4] = b"NGX1";
const READY_MAGIC: &[u8; 4] = b"NGXR";
const FAILURE_MAGIC: &[u8; 4] = b"NGXF";
const FAILURE_MAX: usize = 4 * 1024;
/// Caracteres que se conservan de un motivo.
const REASON_CHARS: usize = 200;
const EXTENSION: u8 = 1;
const UNREADABLE: u8 = 2;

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

/// El aviso de que el pedido llegó completo. Va antes que cualquier respuesta.
pub fn write_ready(writer: &mut impl Write) -> io::Result<()> {
    writer.write_all(READY_MAGIC)?;
    writer.flush()
}

pub fn read_ready(reader: &mut impl Read) -> io::Result<()> {
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    if &magic != READY_MAGIC {
        return Err(invalid());
    }
    Ok(())
}

/// Lo que contesta el hijo.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Response(Response),
    Failure(Failure),
}

/// Por qué no hay respuesta. El motivo es para el log; al recibirlo ya está limpio y recortado.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// De la extensión.
    Extension(String),
    /// El sistema no pudo leer el archivo.
    Unreadable(String),
}

/// El reverso de [`read_answer`] cuando no hay respuesta que escribir con
/// [`preview_wire::write_response`].
pub fn write_failure(writer: &mut impl Write, failure: &Failure) -> io::Result<()> {
    let (kind, reason) = match failure {
        Failure::Extension(reason) => (EXTENSION, reason),
        Failure::Unreadable(reason) => (UNREADABLE, reason),
    };
    let reason = clean_line(reason, REASON_CHARS);
    writer.write_all(FAILURE_MAGIC)?;
    writer.write_all(&[kind])?;
    writer.write_all(&(reason.len() as u32).to_le_bytes())?;
    writer.write_all(reason.as_bytes())?;
    writer.flush()
}

/// No confía en quien escribe: revisa el largo antes de reservar y vuelve a limpiar el motivo.
pub fn read_answer(reader: &mut impl Read) -> io::Result<Answer> {
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    if &magic != FAILURE_MAGIC {
        let response = preview_wire::read_response(&mut magic.as_slice().chain(reader))?;
        return Ok(Answer::Response(response));
    }
    let mut kind = [0];
    reader.read_exact(&mut kind)?;
    let failure = match kind[0] {
        EXTENSION => Failure::Extension,
        UNREADABLE => Failure::Unreadable,
        _ => return Err(invalid()),
    };
    let length = read_u32(reader)? as usize;
    if length > FAILURE_MAX {
        return Err(invalid());
    }
    let reason = read_bytes(reader, length)?;
    let reason = String::from_utf8_lossy(&reason);
    Ok(Answer::Failure(failure(clean_line(&reason, REASON_CHARS))))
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

    fn raw_failure(kind: u8, reason: &[u8]) -> Vec<u8> {
        let mut bytes = FAILURE_MAGIC.to_vec();
        bytes.push(kind);
        bytes.extend((reason.len() as u32).to_le_bytes());
        bytes.extend(reason);
        bytes
    }

    #[test]
    fn only_the_exact_notice_means_ready() {
        let mut bytes = Vec::new();
        write_ready(&mut bytes).unwrap();
        read_ready(&mut bytes.as_slice()).unwrap();
        for end in 0..bytes.len() {
            let error = read_ready(&mut &bytes[..end]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof, "hasta {end}");
        }
        for other in [MAGIC, FAILURE_MAGIC, b"NGP1"] {
            let error = read_ready(&mut other.as_slice()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn answers_and_failures_are_told_apart() {
        for failure in [
            Failure::Extension("módulo inválido".into()),
            Failure::Unreadable("red caída".into()),
        ] {
            let mut bytes = Vec::new();
            write_failure(&mut bytes, &failure).unwrap();
            for end in 0..bytes.len() {
                assert!(read_answer(&mut &bytes[..end]).is_err(), "hasta {end}");
            }
            let answer = read_answer(&mut bytes.as_slice()).unwrap();
            assert_eq!(answer, Answer::Failure(failure));

            // Un mensaje con la forma exacta de una falla sigue siendo un mensaje.
            let imitation = String::from_utf8(bytes).unwrap();
            let response = Response::Message(imitation);
            let mut bytes = Vec::new();
            preview_wire::write_response(&mut bytes, &response).unwrap();
            let answer = read_answer(&mut bytes.as_slice()).unwrap();
            assert_eq!(answer, Answer::Response(response));
        }
        for kind in [0, 3, u8::MAX] {
            let error = read_answer(&mut raw_failure(kind, b"x").as_slice()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{kind}");
        }
    }

    #[test]
    fn reasons_are_cleaned_and_shortened_on_both_sides() {
        let hostile = format!("a\n\r\u{202e}b{}", "ñ".repeat(REASON_CHARS));
        let expected = format!("ab{}", "ñ".repeat(REASON_CHARS - 2));
        let mut written = Vec::new();
        write_failure(&mut written, &Failure::Extension(hostile.clone())).unwrap();
        assert_eq!(written, raw_failure(EXTENSION, expected.as_bytes()));
        // Escrito por un hijo que se salta la limpieza.
        for (raw, expected) in [
            (hostile.as_bytes(), expected.as_str()),
            (&b"\xffmal\0o"[..], "\u{fffd}malo"),
        ] {
            let answer = read_answer(&mut raw_failure(EXTENSION, raw).as_slice()).unwrap();
            assert_eq!(answer, Answer::Failure(Failure::Extension(expected.into())));
        }
    }

    #[test]
    fn oversized_reason_is_rejected_from_the_header() {
        for length in [FAILURE_MAX as u32 + 1, u32::MAX] {
            let mut bytes = FAILURE_MAGIC.to_vec();
            bytes.push(EXTENSION);
            bytes.extend(length.to_le_bytes());
            let error = read_answer(&mut bytes.as_slice()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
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
