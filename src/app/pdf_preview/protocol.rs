//! No paths, credentials or document text in the command line or diagnostics.
use std::io::{self, Read, Write};

use crate::library::{MAX_FILE_BYTES as MAX_PDF, MAX_PAGES};
pub const MAX_PNG: usize = 9 * 1024 * 1024;
pub const MAX_PIXELS: u32 = 2_000_000;
pub const BUNDLED_FONT: u32 = 1;
pub const INTERPRETER_WARNING: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub page: u32,
    pub pages: u32,
    pub edge: u32,
}

fn check(ok: bool) -> io::Result<()> {
    ok.then_some(()).ok_or(io::ErrorKind::InvalidData.into())
}

fn word(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

fn end(input: &mut impl Read) -> io::Result<()> {
    check(input.read(&mut [0])? == 0)
}

impl Request {
    pub fn valid(self, bytes: usize) -> bool {
        (1..=MAX_PAGES as u32).contains(&self.pages)
            && (1..=self.pages).contains(&self.page)
            && (1..=2048).contains(&self.edge)
            && (1..=MAX_PDF).contains(&bytes)
    }

    pub fn accepts(self, width: u32, height: u32) -> bool {
        (1..=self.edge).contains(&width)
            && (1..=self.edge).contains(&height)
            && width.checked_mul(height).is_some_and(|n| n <= MAX_PIXELS)
    }

    pub fn send(self, mut out: impl Write, pdf: &[u8]) -> io::Result<()> {
        check(self.valid(pdf.len()))?;
        out.write_all(b"SMP1")?;
        for n in [self.page, self.pages, self.edge, pdf.len() as u32] {
            out.write_all(&n.to_be_bytes())?;
        }
        out.write_all(pdf)
    }

    pub fn read(mut input: impl Read) -> io::Result<(Self, Vec<u8>)> {
        check(word(&mut input)? == u32::from_be_bytes(*b"SMP1"))?;
        let request = Self {
            page: word(&mut input)?,
            pages: word(&mut input)?,
            edge: word(&mut input)?,
        };
        let len = word(&mut input)? as usize;
        check(request.valid(len))?;
        let mut pdf = vec![0; len];
        input.read_exact(&mut pdf)?;
        end(&mut input)?;
        Ok((request, pdf))
    }
}

#[derive(Debug)]
pub struct Preview {
    pub warnings: u32,
    pub png: Vec<u8>,
}

impl Preview {
    pub fn send(&self, mut out: impl Write) -> io::Result<()> {
        check(self.png.len() <= MAX_PNG)?;
        out.write_all(b"SMR1")?;
        for n in [self.warnings, self.png.len() as u32] {
            out.write_all(&n.to_be_bytes())?;
        }
        out.write_all(&self.png)?;
        out.flush()
    }

    pub fn read(mut input: impl Read, request: Request) -> io::Result<Self> {
        check(word(&mut input)? == u32::from_be_bytes(*b"SMR1"))?;
        let warnings = word(&mut input)?;
        check(warnings & !(BUNDLED_FONT | INTERPRETER_WARNING) == 0)?;
        let len = word(&mut input)? as usize;
        check((57..=MAX_PNG).contains(&len))?;
        let mut png = vec![0; len];
        input.read_exact(&mut png)?;
        end(&mut input)?;
        check(
            png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                && png.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"),
        )?;
        let mut dims = &png[16..24];
        check(request.accepts(word(&mut dims)?, word(&mut dims)?))?;
        Ok(Self { warnings, png })
    }
}
