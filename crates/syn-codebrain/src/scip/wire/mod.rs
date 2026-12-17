pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

pub enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn varint(&mut self) -> Option<u64> {
        let mut out = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.buf.get(self.pos)?;
            self.pos += 1;
            out |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(out);
            }
        }
        None
    }

    pub fn field(&mut self) -> Option<(u32, Value<'a>)> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let key = self.varint()?;
        let (num, wire) = ((key >> 3) as u32, key & 7);
        let value = match wire {
            0 => Value::Varint(self.varint()?),
            1 => {
                self.pos += 8;
                Value::Fixed
            }
            2 => {
                let len = self.varint()? as usize;
                let s = self.buf.get(self.pos..self.pos + len)?;
                self.pos += len;
                Value::Bytes(s)
            }
            5 => {
                self.pos += 4;
                Value::Fixed
            }
            _ => return None,
        };
        Some((num, value))
    }
}

pub fn packed_i32(bytes: &[u8]) -> Vec<i32> {
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();
    while let Some(v) = r.varint() {
        out.push(v as i32);
    }
    out
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Debug, Default)]
pub struct Occurrence {
    pub line: usize,
    pub symbol: String,
    pub roles: i32,
}

#[derive(Debug, Default)]
pub struct Relationship {
    pub symbol: String,
    pub is_implementation: bool,
}

#[derive(Debug, Default)]
pub struct SymbolInfo {
    pub symbol: String,
    pub relationships: Vec<Relationship>,
}

#[derive(Debug, Default)]
pub struct Document {
    pub relative_path: String,
    pub occurrences: Vec<Occurrence>,
    pub symbols: Vec<SymbolInfo>,
}

pub fn documents(index: &[u8]) -> Vec<Document> {
    let mut r = Reader::new(index);
    let mut out = Vec::new();
    while let Some((num, v)) = r.field() {
        if let (2, Value::Bytes(b)) = (num, v) {
            out.push(document(b));
        }
    }
    out
}

fn document(b: &[u8]) -> Document {
    let mut d = Document::default();
    let mut r = Reader::new(b);
    while let Some((num, v)) = r.field() {
        match (num, v) {
            (1, Value::Bytes(s)) => d.relative_path = text(s),
            (2, Value::Bytes(s)) => d.occurrences.push(occurrence(s)),
            (3, Value::Bytes(s)) => d.symbols.push(symbol_info(s)),
            _ => {}
        }
    }
    d
}

fn occurrence(b: &[u8]) -> Occurrence {
    let mut o = Occurrence::default();
    let mut r = Reader::new(b);
    while let Some((num, v)) = r.field() {
        match (num, v) {
            (1, Value::Bytes(s)) => o.line = packed_i32(s).first().map(|l| *l as usize + 1).unwrap_or(0),
            (2, Value::Bytes(s)) => o.symbol = text(s),
            (3, Value::Varint(x)) => o.roles = x as i32,
            _ => {}
        }
    }
    o
}

fn symbol_info(b: &[u8]) -> SymbolInfo {
    let mut s = SymbolInfo::default();
    let mut r = Reader::new(b);
    while let Some((num, v)) = r.field() {
        match (num, v) {
            (1, Value::Bytes(x)) => s.symbol = text(x),
            (4, Value::Bytes(x)) => s.relationships.push(relationship(x)),
            _ => {}
        }
    }
    s
}

fn relationship(b: &[u8]) -> Relationship {
    let mut rel = Relationship::default();
    let mut r = Reader::new(b);
    while let Some((num, v)) = r.field() {
        match (num, v) {
            (1, Value::Bytes(x)) => rel.symbol = text(x),
            (3, Value::Varint(x)) => rel.is_implementation = x != 0,
            _ => {}
        }
    }
    rel
}
