//! ASCII Quake `ENTITIES` lump parser.

use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct EntityDict {
    pub fields: BTreeMap<String, String>,
}

impl EntityDict {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    pub fn classname(&self) -> &str {
        self.get("classname").unwrap_or("")
    }

    pub fn origin(&self) -> [f32; 3] {
        parse_vec3(self.get("origin").unwrap_or("0 0 0"))
    }

    pub fn angle(&self) -> f32 {
        if let Some(a) = self.get("angle") {
            return a.parse::<f32>().unwrap_or(0.0);
        }
        if let Some(ang) = self.get("angles") {
            let v = parse_vec3(ang);
            return v[1];
        }
        0.0
    }

    pub fn f32_field(&self, key: &str, default: f32) -> f32 {
        self.get(key)
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(default)
    }

    pub fn i32_field(&self, key: &str, default: i32) -> i32 {
        self.get(key)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(default)
    }

    pub fn model_index(&self) -> Option<usize> {
        let m = self.get("model")?;
        m.strip_prefix('*')?.parse::<usize>().ok()
    }
}

pub fn parse_vec3(s: &str) -> [f32; 3] {
    let mut it = s.split_whitespace().filter_map(|p| p.parse::<f32>().ok());
    [
        it.next().unwrap_or(0.0),
        it.next().unwrap_or(0.0),
        it.next().unwrap_or(0.0),
    ]
}

pub fn parse_entities(text: &str) -> Vec<EntityDict> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Find opening '{'
        while i < bytes.len() && bytes[i] != b'{' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        i += 1;
        let mut ent = EntityDict::default();
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] == b'}' {
                i += 1;
                break;
            }
            if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i] != b'"' {
                i += 1;
                continue;
            }
            let Some((key, next_i)) = read_quoted(bytes, i) else {
                break;
            };
            i = next_i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let Some((val, next_i2)) = read_quoted(bytes, i) else {
                break;
            };
            i = next_i2;
            ent.fields.insert(key.to_ascii_lowercase(), val);
        }
        if !ent.fields.is_empty() {
            out.push(ent);
        }
    }
    out
}

fn read_quoted(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if start >= bytes.len() || bytes[start] != b'"' {
        return None;
    }
    let mut i = start + 1;
    let mut s = String::new();
    while i < bytes.len() && bytes[i] != b'"' {
        s.push(bytes[i] as char);
        i += 1;
    }
    Some((s, (i + 1).min(bytes.len())))
}
