//! Sandboxed QuakeC v6 bytecode interpreter with strict instruction budgets and bounds checks.

use crate::progs::{ProgsDat, QcError};

pub const DEFAULT_INSN_BUDGET: usize = 250_000;

/// Simple QuakeC edict storage (bounded flat array of 32-bit words).
#[derive(Clone, Debug)]
pub struct Edict {
    pub in_use: bool,
    pub fields: Vec<u32>,
}

/// Sandboxed QuakeC virtual machine supporting `qsextensions` discovery and core builtins.
pub struct QcVm {
    pub progs: ProgsDat,
    pub globals: Vec<u32>,
    pub edicts: Vec<Edict>,
    pub prng_state: u32,
    pub log_lines: Vec<String>,
    pub precached_models: Vec<String>,
    pub precached_sounds: Vec<String>,
}

impl QcVm {
    pub fn new(progs: ProgsDat) -> Self {
        let globals = progs.globals.clone();
        let efields = progs.entity_fields.max(128);
        let world = Edict {
            in_use: true,
            fields: vec![0; efields],
        };
        Self {
            progs,
            globals,
            edicts: vec![world],
            prng_state: 0x1337_BEEF,
            log_lines: Vec::new(),
            precached_models: Vec::new(),
            precached_sounds: Vec::new(),
        }
    }

    #[inline]
    fn get_f(&self, ofs: i16) -> f32 {
        let i = ofs as usize;
        f32::from_bits(self.globals.get(i).copied().unwrap_or(0))
    }
    #[inline]
    fn set_f(&mut self, ofs: i16, v: f32) {
        if let Some(slot) = self.globals.get_mut(ofs as usize) {
            *slot = v.to_bits();
        }
    }
    #[inline]
    fn get_i(&self, ofs: i16) -> i32 {
        self.globals.get(ofs as usize).copied().unwrap_or(0) as i32
    }
    #[inline]
    fn set_i(&mut self, ofs: i16, v: i32) {
        if let Some(slot) = self.globals.get_mut(ofs as usize) {
            *slot = v as u32;
        }
    }
    #[inline]
    fn get_str(&self, ofs: i32) -> String {
        if ofs < 0 || ofs as usize >= self.progs.strings.len() {
            return String::new();
        }
        let s = &self.progs.strings[ofs as usize..];
        let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
        String::from_utf8_lossy(&s[..end]).into_owned()
    }

    pub fn call_by_name(&mut self, name: &str, budget: usize) -> Result<usize, QcError> {
        let Some(fn_idx) = self.progs.find_function(name) else {
            return Ok(0);
        };
        self.exec_function(fn_idx, budget)
    }

    pub fn exec_function(&mut self, fn_idx: usize, budget: usize) -> Result<usize, QcError> {
        let Some(func) = self.progs.functions.get(fn_idx).cloned() else {
            return Ok(0);
        };
        if func.first_statement < 0 {
            self.call_builtin((-func.first_statement) as u32);
            return Ok(1);
        }

        let mut pc = func.first_statement as usize;
        let mut stack: Vec<(usize, i32, i32, Vec<u32>)> = Vec::with_capacity(32);
        let mut ops = 0usize;

        while pc < self.progs.statements.len() {
            ops += 1;
            if ops > budget {
                return Err(QcError::BudgetExceeded(budget));
            }
            let st = self.progs.statements[pc];
            pc += 1;

            match st.op {
                0 => {
                    // OP_DONE / OP_RETURN
                    if let Some((ret_pc, pstart, locs, saved)) = stack.pop() {
                        for (k, v) in saved.into_iter().enumerate() {
                            if let Some(slot) = self.globals.get_mut((pstart as usize) + k) {
                                *slot = v;
                            }
                        }
                        let _ = locs;
                        pc = ret_pc;
                    } else {
                        break;
                    }
                }
                1 => {
                    let r = self.get_f(st.a) * self.get_f(st.b);
                    self.set_f(st.c, r);
                }
                2 => {
                    let va = [self.get_f(st.a), self.get_f(st.a + 1), self.get_f(st.a + 2)];
                    let s = self.get_f(st.b);
                    self.set_f(st.c, va[0] * s);
                    self.set_f(st.c + 1, va[1] * s);
                    self.set_f(st.c + 2, va[2] * s);
                }
                3 => {
                    let s = self.get_f(st.a);
                    let vb = [self.get_f(st.b), self.get_f(st.b + 1), self.get_f(st.b + 2)];
                    self.set_f(st.c, s * vb[0]);
                    self.set_f(st.c + 1, s * vb[1]);
                    self.set_f(st.c + 2, s * vb[2]);
                }
                4 => {
                    let dot = self.get_f(st.a) * self.get_f(st.b)
                        + self.get_f(st.a + 1) * self.get_f(st.b + 1)
                        + self.get_f(st.a + 2) * self.get_f(st.b + 2);
                    self.set_f(st.c, dot);
                }
                5 => {
                    let b = self.get_f(st.b);
                    self.set_f(st.c, if b != 0.0 { self.get_f(st.a) / b } else { 0.0 });
                }
                6 => self.set_f(st.c, self.get_f(st.a) + self.get_f(st.b)),
                7 => {
                    for k in 0..3 {
                        let v = self.get_f(st.a + k) + self.get_f(st.b + k);
                        self.set_f(st.c + k, v);
                    }
                }
                8 => self.set_f(st.c, self.get_f(st.a) - self.get_f(st.b)),
                9 => {
                    for k in 0..3 {
                        let v = self.get_f(st.a + k) - self.get_f(st.b + k);
                        self.set_f(st.c + k, v);
                    }
                }
                10 => self.set_f(st.c, if self.get_f(st.a) == self.get_f(st.b) { 1.0 } else { 0.0 }),
                11 => {
                    let eq = self.get_f(st.a) == self.get_f(st.b)
                        && self.get_f(st.a + 1) == self.get_f(st.b + 1)
                        && self.get_f(st.a + 2) == self.get_f(st.b + 2);
                    self.set_f(st.c, if eq { 1.0 } else { 0.0 });
                }
                12 => self.set_f(st.c, if self.get_i(st.a) == self.get_i(st.b) { 1.0 } else { 0.0 }),
                13 => self.set_f(st.c, if self.get_i(st.a) == self.get_i(st.b) { 1.0 } else { 0.0 }),
                14 => self.set_f(st.c, if self.get_f(st.a) != self.get_f(st.b) { 1.0 } else { 0.0 }),
                15 => {
                    let ne = self.get_f(st.a) != self.get_f(st.b)
                        || self.get_f(st.a + 1) != self.get_f(st.b + 1)
                        || self.get_f(st.a + 2) != self.get_f(st.b + 2);
                    self.set_f(st.c, if ne { 1.0 } else { 0.0 });
                }
                16 => self.set_f(st.c, if self.get_i(st.a) != self.get_i(st.b) { 1.0 } else { 0.0 }),
                17 => self.set_f(st.c, if self.get_i(st.a) != self.get_i(st.b) { 1.0 } else { 0.0 }),
                18 => self.set_f(st.c, if self.get_f(st.a) <= self.get_f(st.b) { 1.0 } else { 0.0 }),
                19 => self.set_f(st.c, if self.get_f(st.a) >= self.get_f(st.b) { 1.0 } else { 0.0 }),
                20 => self.set_f(st.c, if self.get_f(st.a) < self.get_f(st.b) { 1.0 } else { 0.0 }),
                21 => self.set_f(st.c, if self.get_f(st.a) > self.get_f(st.b) { 1.0 } else { 0.0 }),
                // LOAD_F / LOAD_S / LOAD_ENT / LOAD_FLD / LOAD_FNC
                22 | 24 | 25 | 26 | 27 => {
                    let e = self.get_i(st.a) as usize;
                    let fld = self.get_i(st.b) as usize;
                    let val = self.edicts.get(e).and_then(|ed| ed.fields.get(fld)).copied().unwrap_or(0);
                    self.set_i(st.c, val as i32);
                }
                23 => {
                    // LOAD_V
                    let e = self.get_i(st.a) as usize;
                    let fld = self.get_i(st.b) as usize;
                    for k in 0..3 {
                        let val = self.edicts.get(e).and_then(|ed| ed.fields.get(fld + k)).copied().unwrap_or(0);
                        self.set_i(st.c + k as i16, val as i32);
                    }
                }
                // ADDRESS
                28 => {
                    let e = self.get_i(st.a);
                    let fld = self.get_i(st.b);
                    self.set_i(st.c, ((e & 0xFFFF) << 16) | (fld & 0xFFFF));
                }
                // STORE_F / STORE_S / STORE_ENT / STORE_FLD / STORE_FNC
                29 | 31 | 32 | 33 | 34 => {
                    let val = self.get_i(st.a);
                    self.set_i(st.b, val);
                }
                30 => {
                    // STORE_V
                    for k in 0..3 {
                        let v = self.get_i(st.a + k);
                        self.set_i(st.b + k, v);
                    }
                }
                // STOREP_F / S / ENT / FLD / FNC
                35 | 37 | 38 | 39 | 40 => {
                    let val = self.get_i(st.a) as u32;
                    let ptr = self.get_i(st.b);
                    let e = ((ptr >> 16) & 0xFFFF) as usize;
                    let fld = (ptr & 0xFFFF) as usize;
                    if let Some(slot) = self.edicts.get_mut(e).and_then(|ed| ed.fields.get_mut(fld)) {
                        *slot = val;
                    }
                }
                36 => {
                    // STOREP_V
                    let ptr = self.get_i(st.b);
                    let e = ((ptr >> 16) & 0xFFFF) as usize;
                    let fld = (ptr & 0xFFFF) as usize;
                    for k in 0..3 {
                        let val = self.get_i(st.a + k as i16) as u32;
                        if let Some(slot) = self.edicts.get_mut(e).and_then(|ed| ed.fields.get_mut(fld + k)) {
                            *slot = val;
                        }
                    }
                }
                41 => {
                    // OP_RETURN
                    for k in 0..3 {
                        let v = self.get_i(st.a + k);
                        self.set_i(1 + k, v);
                    }
                    if let Some((ret_pc, pstart, _, saved)) = stack.pop() {
                        for (k, v) in saved.into_iter().enumerate() {
                            if let Some(slot) = self.globals.get_mut((pstart as usize) + k) {
                                *slot = v;
                            }
                        }
                        pc = ret_pc;
                    } else {
                        break;
                    }
                }
                42 => self.set_f(st.c, if self.get_f(st.a) == 0.0 { 1.0 } else { 0.0 }),
                43 => {
                    let z = self.get_f(st.a) == 0.0 && self.get_f(st.a + 1) == 0.0 && self.get_f(st.a + 2) == 0.0;
                    self.set_f(st.c, if z { 1.0 } else { 0.0 });
                }
                44 | 45 | 46 => self.set_f(st.c, if self.get_i(st.a) == 0 { 1.0 } else { 0.0 }),
                47 => {
                    if self.get_f(st.a) != 0.0 {
                        pc = (pc as i32 + st.b as i32 - 1).max(0) as usize;
                    }
                }
                48 => {
                    if self.get_f(st.a) == 0.0 {
                        pc = (pc as i32 + st.b as i32 - 1).max(0) as usize;
                    }
                }
                49 => {
                    pc = (pc as i32 + st.a as i32 - 1).max(0) as usize;
                }
                // OP_CALL0..8
                50..=58 => {
                    let target = self.get_i(st.a) as usize;
                    if let Some(tf) = self.progs.functions.get(target).cloned() {
                        if tf.first_statement < 0 {
                            self.call_builtin((-tf.first_statement) as u32);
                        } else if stack.len() < 32 {
                            let start = tf.parm_start.max(0) as usize;
                            let len = tf.locals.max(0) as usize;
                            let end = (start + len).min(self.globals.len());
                            let saved = if start < end {
                                self.globals[start..end].to_vec()
                            } else {
                                Vec::new()
                            };
                            stack.push((pc, tf.parm_start, tf.locals, saved));
                            pc = tf.first_statement as usize;
                        }
                    }
                }
                60 => {
                    // OP_AND
                    self.set_f(st.c, if self.get_f(st.a) != 0.0 && self.get_f(st.b) != 0.0 { 1.0 } else { 0.0 });
                }
                61 => {
                    // OP_OR
                    self.set_f(st.c, if self.get_f(st.a) != 0.0 || self.get_f(st.b) != 0.0 { 1.0 } else { 0.0 });
                }
                62 => self.set_f(st.c, ((self.get_f(st.a) as i32) & (self.get_f(st.b) as i32)) as f32),
                63 => self.set_f(st.c, ((self.get_f(st.a) as i32) | (self.get_f(st.b) as i32)) as f32),
                _ => {}
            }
        }
        Ok(ops)
    }

    fn call_builtin(&mut self, id: u32) {
        match id {
            // random()
            7 => {
                self.prng_state = self.prng_state.wrapping_mul(1664525).wrapping_add(1013904223);
                let r = (self.prng_state >> 8) as f32 / 16777216.0;
                self.set_f(1, r);
            }
            // vlen(vec)
            12 => {
                let x = self.get_f(4);
                let y = self.get_f(5);
                let z = self.get_f(6);
                self.set_f(1, (x * x + y * y + z * z).sqrt());
            }
            // vectoyaw(vec)
            13 => {
                let x = self.get_f(4);
                let y = self.get_f(5);
                let mut yaw = y.atan2(x).to_degrees();
                if yaw < 0.0 {
                    yaw += 360.0;
                }
                self.set_f(1, yaw);
            }
            // spawn()
            14 => {
                if self.edicts.len() < 4096 {
                    let idx = self.edicts.len();
                    self.edicts.push(Edict {
                        in_use: true,
                        fields: vec![0; self.progs.entity_fields.max(128)],
                    });
                    self.set_i(1, idx as i32);
                }
            }
            // remove(ent)
            15 => {
                let e = self.get_i(4) as usize;
                if let Some(ed) = self.edicts.get_mut(e) {
                    ed.in_use = false;
                }
            }
            // precache_sound(s) / precache_model(s)
            19 => {
                let s = self.get_str(self.get_i(4));
                if !s.is_empty() {
                    self.precached_sounds.push(s);
                }
            }
            20 => {
                let s = self.get_str(self.get_i(4));
                if !s.is_empty() {
                    self.precached_models.push(s);
                }
            }
            // dprint / bprint
            23 | 25 => {
                let s = self.get_str(self.get_i(4));
                if !s.is_empty() {
                    self.log_lines.push(s);
                }
            }
            // cvar(name)
            45 => self.set_f(1, 0.0),
            // checkextension(ext) — report modern Quake extension support for qsextensions.qc
            99 => self.set_f(1, 1.0),
            _ => self.set_f(1, 0.0),
        }
    }
}
