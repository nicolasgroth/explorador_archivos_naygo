// Naygo — lectura por tramos de modelos STL binarios y ASCII.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! El archivo nunca se carga entero: cada triángulo pasa directo al [`Welder`].

use super::{weld::Welder, MeshError, Vec3};
use crate::CancellationToken;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

const HEADER: usize = 84;
const RECORD: usize = 50;
/// Una línea ASCII más larga que esto no es un STL.
const LINE_MAX: u64 = 64 * 1024;

pub(super) fn read(
    path: &Path,
    welder: &mut Welder,
    token: &CancellationToken,
) -> Result<(), MeshError> {
    let file = File::open(path).map_err(|_| MeshError::Unreadable)?;
    let length = file.metadata().map_err(|_| MeshError::Unreadable)?.len();
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut header = Vec::with_capacity(HEADER);
    reader
        .by_ref()
        .take(HEADER as u64)
        .read_to_end(&mut header)
        .map_err(|_| MeshError::Unreadable)?;
    if let Some(count) = header.get(80..HEADER) {
        let count = u64::from(u32::from_le_bytes([count[0], count[1], count[2], count[3]]));
        if count > 0 && HEADER as u64 + count * RECORD as u64 <= length {
            return read_binary(&mut reader, count, welder, token);
        }
    }
    read_ascii(&mut header.as_slice().chain(reader), welder, token)
}

fn read_binary(
    reader: &mut impl Read,
    count: u64,
    welder: &mut Welder,
    token: &CancellationToken,
) -> Result<(), MeshError> {
    let mut record = [0_u8; RECORD];
    for index in 0..count {
        if index % 2048 == 0 && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        reader
            .read_exact(&mut record)
            .map_err(|_| MeshError::Unreadable)?;
        // Los primeros 12 bytes son la normal; se recalcula al dibujar.
        let value = |position: usize| {
            let at = 12 + position * 4;
            f32::from_le_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
        };
        let points = [0, 3, 6].map(|first| Vec3 {
            x: value(first),
            y: value(first + 1),
            z: value(first + 2),
        });
        push(points, welder)?;
    }
    Ok(())
}

fn read_ascii(
    reader: &mut impl BufRead,
    welder: &mut Welder,
    token: &CancellationToken,
) -> Result<(), MeshError> {
    let mut line = Vec::new();
    let mut points = [Vec3::default(); 3];
    let mut filled = 0;
    for index in 0_usize.. {
        if index % 4096 == 0 && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        line.clear();
        let read = reader
            .by_ref()
            .take(LINE_MAX)
            .read_until(b'\n', &mut line)
            .map_err(|_| MeshError::Unreadable)?;
        if read == 0 {
            break;
        }
        if read as u64 == LINE_MAX {
            return Err(MeshError::Invalid);
        }
        let Some(rest) = line.trim_ascii().strip_prefix(b"vertex") else {
            continue;
        };
        let rest = std::str::from_utf8(rest).map_err(|_| MeshError::Invalid)?;
        let mut values = rest.split_ascii_whitespace().map(str::parse::<f32>);
        let mut next = || values.next().and_then(Result::ok).ok_or(MeshError::Invalid);
        points[filled] = Vec3 {
            x: next()?,
            y: next()?,
            z: next()?,
        };
        filled += 1;
        if filled == 3 {
            filled = 0;
            push(points, welder)?;
        }
    }
    Ok(())
}

fn push(points: [Vec3; 3], welder: &mut Welder) -> Result<(), MeshError> {
    if points
        .iter()
        .any(|point| !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()))
    {
        return Err(MeshError::Invalid);
    }
    welder.push(points, None);
    Ok(())
}
