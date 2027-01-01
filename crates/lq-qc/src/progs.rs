//! QuakeC `progs.dat` (version 6) parser.

use thiserror::Error;

#[derive(Error, Debug)]
pub enum QcError {
    #[error("progs.dat too small")]
    TooSmall,
    #[error("Unsupported progs.dat version {0} (expected 6)")]
    BadVersion(i32),
    #[error("Section out of bounds: {0}")]
    OutOfBounds(&'static str),
    #[error("Instruction budget exceeded ({0} ops)")]
    BudgetExceeded(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct QcStatement {
    pub op: u16,
    pub a: i16,
    pub b: i16,
    pub c: i16,
}

#[derive(Clone, Debug)]
pub struct QcFunction {
    pub first_statement: i32,
    pub parm_start: i32,
    pub locals: i32,
    pub name: String,
    pub file: String,
    pub numparms: i32,
}

#[derive(Clone, Debug)]
pub struct QcDef {
    pub def_type: u16,
    pub ofs: u16,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct ProgsDat {
    pub crc: i32,
    pub entity_fields: usize,
    pub statements: Vec<QcStatement>,
    pub globaldefs: Vec<QcDef>,
    pub fielddefs: Vec<QcDef>,
    pub functions: Vec<QcFunction>,
    pub strings: Vec<u8>,
    pub globals: Vec<u32>,
}

fn ri32(b: &[u8], o: usize) -> i32 {
    i32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn ru32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn ri16(b: &[u8], o: usize) -> i16 {
    i16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
fn ru16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}

impl ProgsDat {
    pub fn parse(data: &[u8]) -> Result<Self, QcError> {
        if data.len() < 60 {
            return Err(QcError::TooSmall);
        }
        let version = ri32(data, 0);
        if version != 6 {
            return Err(QcError::BadVersion(version));
        }
        let crc = ri32(data, 4);

        let slice = |ofs_i: usize, num_i: usize, elem_sz: usize, label: &'static str| -> Result<&[u8], QcError> {
            let ofs = ri32(data, ofs_i);
            let num = ri32(data, num_i);
            if ofs < 0 || num < 0 {
                return Err(QcError::OutOfBounds(label));
            }
            let start = ofs as usize;
            let len = (num as usize).checked_mul(elem_sz).ok_or(QcError::OutOfBounds(label))?;
            let end = start.checked_add(len).ok_or(QcError::OutOfBounds(label))?;
            if end > data.len() {
                return Err(QcError::OutOfBounds(label));
            }
            Ok(&data[start..end])
        };

        let st_raw = slice(8, 12, 8, "statements")?;
        let gd_raw = slice(16, 20, 8, "globaldefs")?;
        let fd_raw = slice(24, 28, 8, "fielddefs")?;
        let fn_raw = slice(32, 36, 36, "functions")?;
        let strings = slice(40, 44, 1, "strings")?.to_vec();
        let gl_raw = slice(48, 52, 4, "globals")?;
        let entity_fields = ri32(data, 56).max(0) as usize;

        let read_str = |ofs: i32| -> String {
            if ofs < 0 || (ofs as usize) >= strings.len() {
                return String::new();
            }
            let s = &strings[ofs as usize..];
            let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
            String::from_utf8_lossy(&s[..end]).into_owned()
        };

        let statements = st_raw
            .chunks_exact(8)
            .map(|c| QcStatement {
                op: ru16(c, 0),
                a: ri16(c, 2),
                b: ri16(c, 4),
                c: ri16(c, 6),
            })
            .collect();

        let globaldefs = gd_raw
            .chunks_exact(8)
            .map(|c| QcDef {
                def_type: ru16(c, 0),
                ofs: ru16(c, 2),
                name: read_str(ri32(c, 4)),
            })
            .collect();

        let fielddefs = fd_raw
            .chunks_exact(8)
            .map(|c| QcDef {
                def_type: ru16(c, 0),
                ofs: ru16(c, 2),
                name: read_str(ri32(c, 4)),
            })
            .collect();

        let functions = fn_raw
            .chunks_exact(36)
            .map(|c| QcFunction {
                first_statement: ri32(c, 0),
                parm_start: ri32(c, 4),
                locals: ri32(c, 8),
                name: read_str(ri32(c, 16)),
                file: read_str(ri32(c, 20)),
                numparms: ri32(c, 24),
            })
            .collect();

        let globals = gl_raw.chunks_exact(4).map(|c| ru32(c, 0)).collect();

        Ok(Self {
            crc,
            entity_fields,
            statements,
            globaldefs,
            fielddefs,
            functions,
            strings,
            globals,
        })
    }

    pub fn find_function(&self, name: &str) -> Option<usize> {
        self.functions.iter().position(|f| f.name == name)
    }

    pub fn has_source_file(&self, substr: &str) -> bool {
        self.functions.iter().any(|f| f.file.to_ascii_lowercase().contains(&substr.to_ascii_lowercase()))
    }
}
