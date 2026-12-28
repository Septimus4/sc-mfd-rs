//! Just enough protobuf to read the game's telemetry with a schema only known at run time: parse the
//! FileDescriptorProtos found in StarCitizen.exe, then read messages field by field, by name.
use std::collections::HashMap;
use std::sync::Arc;

pub fn varint(buf: &[u8], i: &mut usize) -> Option<u64> {
    let mut shift = 0u32;
    let mut value = 0u64;
    loop {
        let b = *buf.get(*i)?;
        *i += 1;
        value |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Wire {
    Varint(u64),
    I64(u64),
    I32(u32),
    Len(usize, usize), // start, end in the buffer
}

/// Every (field number, value) in a message, in order. None if it isn't a well-formed message.
pub fn fields(buf: &[u8], start: usize, end: usize) -> Option<Vec<(u32, Wire)>> {
    let mut out = Vec::new();
    let mut i = start;
    while i < end {
        let tag = varint(buf, &mut i)?;
        let (num, wt) = ((tag >> 3) as u32, tag & 7);
        let v = match wt {
            0 => Wire::Varint(varint(buf, &mut i)?),
            1 => {
                let b = buf.get(i..i + 8)?;
                i += 8;
                Wire::I64(u64::from_le_bytes(b.try_into().ok()?))
            }
            2 => {
                let n = varint(buf, &mut i)? as usize;
                if i + n > end {
                    return None;
                }
                let w = Wire::Len(i, i + n);
                i += n;
                w
            }
            5 => {
                let b = buf.get(i..i + 4)?;
                i += 4;
                Wire::I32(u32::from_le_bytes(b.try_into().ok()?))
            }
            _ => return None,
        };
        out.push((num, v));
    }
    if i == end {
        Some(out)
    } else {
        None
    }
}

fn text(buf: &[u8], w: Wire) -> String {
    match w {
        Wire::Len(a, b) => String::from_utf8_lossy(&buf[a..b]).into_owned(),
        _ => String::new(),
    }
}

fn int(w: Wire) -> i64 {
    match w {
        Wire::Varint(v) => v as i64,
        Wire::I64(v) => v as i64,
        Wire::I32(v) => v as i32 as i64,
        _ => 0,
    }
}

/// The kinds of field, by their number in a FileDescriptorProto.
pub const TYPES: [&str; 19] = [
    "?", "double", "float", "int64", "uint64", "int32", "fixed64", "fixed32", "bool", "string", "group", "message",
    "bytes", "uint32", "enum", "sfixed32", "sfixed64", "sint32", "sint64",
];

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub number: u32,
    pub label: u32,
    pub ty: u32,
    pub type_name: String,
    pub presence: bool,
}

#[derive(Debug, Default)]
pub struct MessageDesc {
    pub fields: Vec<Field>,
}

impl MessageDesc {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }
}

#[derive(Debug, Default)]
pub struct EnumDesc {
    /// what each value's name starts with, such as VEHICLE_COMPONENT_DEPLOYMENT_STATE_
    prefix: String,
    pub name: String,
    pub values: Vec<(String, i32)>,
}

#[derive(Debug, Clone)]
pub struct Method {
    pub name: String,
    pub input: String,
    pub output: String,
}

#[derive(Debug, Default)]
pub struct Pool {
    pub messages: HashMap<String, Arc<MessageDesc>>,
    pub enums: HashMap<String, Arc<EnumDesc>>,
    pub services: HashMap<String, Vec<Method>>,
}

/// What a FileDescriptorProto says about itself: (name, package, has messages or services).
pub fn file_summary(blob: &[u8]) -> Option<(String, String, bool)> {
    let f = fields(blob, 0, blob.len())?;
    let mut name = String::new();
    let mut package = String::new();
    let mut any = false;
    for (n, w) in f {
        match n {
            1 => name = text(blob, w),
            2 => package = text(blob, w),
            4 | 6 => any = true,
            _ => {}
        }
    }
    Some((name, package, any))
}

impl Pool {
    /// Add a serialized FileDescriptorProto.
    pub fn add_file(&mut self, blob: &[u8]) -> Result<(), String> {
        let f = fields(blob, 0, blob.len()).ok_or("not a file descriptor")?;
        let mut package = String::new();
        let mut proto3 = false;
        for (n, w) in &f {
            match n {
                2 => package = text(blob, *w),
                12 => proto3 = text(blob, *w) == "proto3",
                _ => {}
            }
        }
        let prefix = if package.is_empty() { String::new() } else { format!(".{package}") };
        for (n, w) in &f {
            if let Wire::Len(a, b) = *w {
                match n {
                    4 => self.add_message(blob, a, b, &prefix, proto3)?,
                    5 => self.add_enum(blob, a, b, &prefix)?,
                    6 => self.add_service(blob, a, b, &prefix)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Read a schema written the way `sctelemetry::describe` prints one: each thing's full name, one field a line.
    pub fn from_text(text: &str) -> Result<Pool, String> {
        let mut pool = Pool::default();
        // (message, its fields), kept until every enum's name is known
        let mut messages: Vec<(String, Vec<Field>)> = Vec::new();
        let (mut kind, mut name) = ("", String::new());
        let mut values: Vec<(String, i32)> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let bad = || format!("line {} of the schema isn't right: {line}", n + 1);
            let line = line.trim();
            let words: Vec<&str> = line.trim_end_matches(';').split_whitespace().collect();
            match words.as_slice() {
                [] => {}
                [what @ ("service" | "message" | "enum"), of, "{"] => {
                    (kind, name) = (what, of.to_string());
                    match *what {
                        "service" => drop(pool.services.insert(name.clone(), Vec::new())),
                        "message" => messages.push((name.clone(), Vec::new())),
                        _ => values.clear(),
                    }
                }
                ["}"] => {
                    if kind == "enum" {
                        let short = name.rsplit('.').next().unwrap_or("").to_string();
                        let desc =
                            EnumDesc { prefix: prefix_of(&short), name: short, values: std::mem::take(&mut values) };
                        pool.enums.insert(name.clone(), Arc::new(desc));
                    }
                    kind = "";
                }
                ["rpc", call, "returns", output] if kind == "service" => {
                    let (method, input) = call.trim_end_matches(')').split_once('(').ok_or_else(bad)?;
                    let output = output.trim_matches(|c| c == '(' || c == ')');
                    pool.services.get_mut(&name).ok_or_else(bad)?.push(Method {
                        name: method.into(),
                        input: input.into(),
                        output: output.into(),
                    });
                }
                [value, "=", number] if kind == "enum" => {
                    values.push((value.to_string(), number.parse().map_err(|_| bad())?));
                }
                [label @ .., ty, field, "=", number] if kind == "message" => {
                    let scalar = TYPES.iter().position(|t| t == ty).unwrap_or(0) as u32;
                    messages.last_mut().ok_or_else(bad)?.1.push(Field {
                        name: field.to_string(),
                        number: number.parse().map_err(|_| bad())?,
                        label: if label == ["repeated"] { 3 } else { 1 },
                        ty: scalar,
                        type_name: if scalar == 0 { format!(".{ty}") } else { String::new() },
                        presence: label == ["optional"],
                    });
                }
                _ => return Err(bad()),
            }
        }
        for (name, mut fields) in messages {
            for f in fields.iter_mut().filter(|f| f.ty == 0) {
                f.ty = if pool.enums.contains_key(&f.type_name) { 14 } else { 11 };
            }
            pool.messages.insert(name, Arc::new(MessageDesc { fields }));
        }
        Ok(pool)
    }

    fn add_message(&mut self, buf: &[u8], a: usize, b: usize, prefix: &str, proto3: bool) -> Result<(), String> {
        let f = fields(buf, a, b).ok_or("bad message descriptor")?;
        let name = f.iter().find(|(n, _)| *n == 1).map(|(_, w)| text(buf, *w)).unwrap_or_default();
        let full = format!("{prefix}.{name}");
        let mut desc = MessageDesc { fields: Vec::new() };
        for (n, w) in &f {
            let Wire::Len(x, y) = *w else { continue };
            match n {
                2 => {
                    let ff = fields(buf, x, y).ok_or("bad field descriptor")?;
                    let mut fd = Field {
                        name: String::new(),
                        number: 0,
                        label: 1,
                        ty: 0,
                        type_name: String::new(),
                        presence: false,
                    };
                    let mut oneof = false;
                    let mut p3opt = false;
                    for (k, v) in ff {
                        match k {
                            1 => fd.name = text(buf, v),
                            3 => fd.number = int(v) as u32,
                            4 => fd.label = int(v) as u32,
                            5 => fd.ty = int(v) as u32,
                            6 => fd.type_name = text(buf, v),
                            9 => oneof = true,
                            17 => p3opt = int(v) != 0,
                            _ => {}
                        }
                    }
                    fd.presence = fd.label != 3 && (fd.ty == 11 || fd.ty == 10 || !proto3 || oneof || p3opt);
                    desc.fields.push(fd);
                }
                3 => self.add_message(buf, x, y, &full, proto3)?,
                4 => self.add_enum(buf, x, y, &full)?,
                _ => {}
            }
        }
        self.messages.insert(full, Arc::new(desc));
        Ok(())
    }

    fn add_enum(&mut self, buf: &[u8], a: usize, b: usize, prefix: &str) -> Result<(), String> {
        let f = fields(buf, a, b).ok_or("bad enum descriptor")?;
        let mut e = EnumDesc::default();
        for (n, w) in f {
            match n {
                1 => e.name = text(buf, w),
                2 => {
                    if let Wire::Len(x, y) = w {
                        let vf = fields(buf, x, y).ok_or("bad enum value")?;
                        let mut name = String::new();
                        let mut num = 0i32;
                        for (k, v) in vf {
                            match k {
                                1 => name = text(buf, v),
                                2 => num = int(v) as i32,
                                _ => {}
                            }
                        }
                        e.values.push((name, num));
                    }
                }
                _ => {}
            }
        }
        e.prefix = prefix_of(&e.name);
        self.enums.insert(format!("{prefix}.{}", e.name), Arc::new(e));
        Ok(())
    }

    fn add_service(&mut self, buf: &[u8], a: usize, b: usize, prefix: &str) -> Result<(), String> {
        let f = fields(buf, a, b).ok_or("bad service descriptor")?;
        let mut name = String::new();
        let mut methods = Vec::new();
        for (n, w) in f {
            match n {
                1 => name = text(buf, w),
                2 => {
                    if let Wire::Len(x, y) = w {
                        let mf = fields(buf, x, y).ok_or("bad method")?;
                        let mut m = Method { name: String::new(), input: String::new(), output: String::new() };
                        for (k, v) in mf {
                            match k {
                                1 => m.name = text(buf, v),
                                2 => m.input = text(buf, v),
                                3 => m.output = text(buf, v),
                                _ => {}
                            }
                        }
                        methods.push(m);
                    }
                }
                _ => {}
            }
        }
        self.services.insert(format!("{}.{name}", prefix.trim_start_matches('.')), methods);
        Ok(())
    }
}

/// A message read with a schema from the pool. Missing fields read as their defaults, as in protobuf.
#[derive(Clone)]
pub struct Msg {
    pub pool: Arc<Pool>,
    pub desc: Arc<MessageDesc>,
    data: Arc<Vec<u8>>,
    wire: Arc<Vec<(u32, Wire)>>,
}

impl Msg {
    pub fn parse(pool: &Arc<Pool>, type_name: &str, data: Vec<u8>) -> Option<Msg> {
        let desc = pool.messages.get(type_name)?.clone();
        let wire = fields(&data, 0, data.len())?;
        Some(Msg { pool: pool.clone(), desc, data: Arc::new(data), wire: Arc::new(wire) })
    }

    fn empty(pool: &Arc<Pool>, desc: Arc<MessageDesc>) -> Msg {
        Msg { pool: pool.clone(), desc, data: Arc::new(Vec::new()), wire: Arc::new(Vec::new()) }
    }

    pub fn has_field_named(&self, name: &str) -> bool {
        self.desc.field(name).is_some()
    }

    fn last(&self, name: &str) -> Option<(&Field, Wire)> {
        let f = self.desc.field(name)?;
        self.wire.iter().rev().find(|(n, _)| *n == f.number).map(|(_, w)| (f, *w))
    }

    /// Like HasField: for a field without presence (a plain proto3 number), always true.
    pub fn has(&self, name: &str) -> bool {
        match self.desc.field(name) {
            None => false,
            Some(f) if !f.presence => true,
            Some(f) => self.wire.iter().any(|(n, _)| *n == f.number),
        }
    }

    pub fn msg(&self, name: &str) -> Msg {
        let sub = self.desc.field(name).and_then(|f| self.pool.messages.get(&f.type_name).cloned());
        let Some(sub) = sub else { return Msg::empty(&self.pool, Arc::new(MessageDesc::default())) };
        match self.last(name) {
            Some((_, Wire::Len(a, b))) => match fields(&self.data, a, b) {
                Some(w) => Msg { pool: self.pool.clone(), desc: sub, data: self.data.clone(), wire: Arc::new(w) },
                None => Msg::empty(&self.pool, sub),
            },
            _ => Msg::empty(&self.pool, sub),
        }
    }

    pub fn msgs(&self, name: &str) -> Vec<Msg> {
        let Some(f) = self.desc.field(name) else { return vec![] };
        let Some(sub) = self.pool.messages.get(&f.type_name).cloned() else { return vec![] };
        self.wire
            .iter()
            .filter(|(n, _)| *n == f.number)
            .filter_map(|(_, w)| match *w {
                Wire::Len(a, b) => fields(&self.data, a, b).map(|ww| Msg {
                    pool: self.pool.clone(),
                    desc: sub.clone(),
                    data: self.data.clone(),
                    wire: Arc::new(ww),
                }),
                _ => None,
            })
            .collect()
    }

    pub fn f64(&self, name: &str) -> f64 {
        match self.last(name) {
            Some((f, w)) => match (f.ty, w) {
                (1, Wire::I64(v)) => f64::from_bits(v),
                (2, Wire::I32(v)) => f32::from_bits(v) as f64,
                (17, Wire::Varint(v)) | (18, Wire::Varint(v)) => (((v >> 1) as i64) ^ -((v & 1) as i64)) as f64,
                (4, Wire::Varint(v)) | (13, Wire::Varint(v)) => v as f64,
                (5, Wire::Varint(v)) => v as i32 as f64,
                (_, w) => int(w) as f64,
            },
            None => 0.0,
        }
    }

    /// A list of floats, packed (as proto3 sends them) or one by one.
    pub fn floats(&self, name: &str) -> Vec<f64> {
        let Some(f) = self.desc.field(name) else { return vec![] };
        let one = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64;
        let mut out = Vec::new();
        for (_, w) in self.wire.iter().filter(|(n, _)| *n == f.number) {
            match *w {
                Wire::Len(a, b) => out.extend(self.data[a..b].as_chunks::<4>().0.iter().map(|b| one(b))),
                Wire::I32(v) => out.push(f32::from_bits(v) as f64),
                _ => {}
            }
        }
        out
    }

    pub fn i64(&self, name: &str) -> i64 {
        match self.last(name) {
            Some((f, Wire::Varint(v))) if f.ty == 17 || f.ty == 18 => ((v >> 1) as i64) ^ -((v & 1) as i64),
            Some((f, w)) if f.ty == 5 || f.ty == 14 => int(w) as i32 as i64,
            Some((_, w)) => int(w),
            None => 0,
        }
    }

    pub fn bool(&self, name: &str) -> bool {
        self.i64(name) != 0
    }

    pub fn str(&self, name: &str) -> String {
        self.last(name).map(|(_, w)| text(&self.data, w)).unwrap_or_default()
    }

    /// The enum value's full name, or None if it isn't one the schema knows.
    pub fn enum_value(&self, name: &str) -> (Option<String>, Option<Arc<EnumDesc>>) {
        let Some(f) = self.desc.field(name) else { return (None, None) };
        let e = self.pool.enums.get(&f.type_name).cloned();
        let v = self.i64(name) as i32;
        (e.as_ref().and_then(|e| e.values.iter().find(|(_, n)| *n == v).map(|(s, _)| s.clone())), e)
    }

    /// Short name of an enum field, e.g. 'DEPLOYED' for VEHICLE_COMPONENT_DEPLOYMENT_STATE_DEPLOYED.
    pub fn enum_name(&self, name: &str) -> String {
        let desc = self.desc.field(name).and_then(|f| self.pool.enums.get(&f.type_name));
        let number = self.i64(name) as i32;
        let Some((e, value)) = desc.and_then(|e| Some((e, e.values.iter().find(|(_, n)| *n == number)?))) else {
            return "UNSPECIFIED".into();
        };
        value.0.strip_prefix(&e.prefix).unwrap_or(&value.0).to_string()
    }
}

fn prefix_of(name: &str) -> String {
    split_camel(name).iter().map(|w| w.to_uppercase()).collect::<Vec<_>>().join("_") + "_"
}

fn split_camel(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch.is_uppercase() && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
    }
    out.push(cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    fn put_len(out: &mut Vec<u8>, num: u32, body: &[u8]) {
        put_varint(out, ((num << 3) | 2) as u64);
        put_varint(out, body.len() as u64);
        out.extend_from_slice(body);
    }
    fn put_int(out: &mut Vec<u8>, num: u32, v: u64) {
        put_varint(out, (num << 3) as u64);
        put_varint(out, v);
    }

    #[test]
    fn reads_a_schema_and_a_message() {
        // enum GearState { GEAR_STATE_UNSPECIFIED = 0; GEAR_STATE_DEPLOYED = 2; }  message M { double speed = 1; GearState gear = 2; }
        let mut ev = Vec::new();
        put_len(&mut ev, 1, b"GEAR_STATE_DEPLOYED");
        put_int(&mut ev, 2, 2);
        let mut en = Vec::new();
        put_len(&mut en, 1, b"GearState");
        put_len(&mut en, 2, &ev);
        let mut f1 = Vec::new();
        put_len(&mut f1, 1, b"speed");
        put_int(&mut f1, 3, 1);
        put_int(&mut f1, 4, 1);
        put_int(&mut f1, 5, 1);
        let mut f2 = Vec::new();
        put_len(&mut f2, 1, b"gear");
        put_int(&mut f2, 3, 2);
        put_int(&mut f2, 4, 1);
        put_int(&mut f2, 5, 14);
        put_len(&mut f2, 6, b".p.GearState");
        let mut m = Vec::new();
        put_len(&mut m, 1, b"M");
        put_len(&mut m, 2, &f1);
        put_len(&mut m, 2, &f2);
        let mut file = Vec::new();
        put_len(&mut file, 1, b"x.proto");
        put_len(&mut file, 2, b"p");
        put_len(&mut file, 4, &m);
        put_len(&mut file, 5, &en);
        put_len(&mut file, 12, b"proto3");
        let mut pool = Pool::default();
        pool.add_file(&file).unwrap();
        let pool = Arc::new(pool);
        let mut data = Vec::new();
        put_varint(&mut data, (1 << 3) | 1);
        data.extend_from_slice(&212.5f64.to_le_bytes());
        put_int(&mut data, 2, 2);
        let msg = Msg::parse(&pool, ".p.M", data).unwrap();
        assert_eq!(msg.f64("speed"), 212.5);
        assert_eq!(msg.enum_name("gear"), "DEPLOYED");
        assert!(msg.has("gear"));
    }
}
