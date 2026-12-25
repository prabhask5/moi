//! Just enough CBOR (RFC 8949) to read what a passkey hands over: the attestation object and its
//! COSE key. Decoding only, of definite lengths, nested at most 16 deep.

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Value>),
    Map(Vec<(Value, Value)>),
    Bool(bool),
    Null,
    /// A float or another simple value: kept as nothing more than that it was there.
    Other,
}

impl Value {
    /// The value under an integer or text key of a map.
    pub fn get(&self, key: &Value) -> Option<&Value> {
        match self {
            Value::Map(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn int(&self, key: i128) -> Option<&Value> {
        self.get(&Value::Int(key))
    }

    pub fn text(&self, key: &str) -> Option<&Value> {
        self.get(&Value::Text(key.into()))
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i128> {
        match self {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

fn short(what: &str) -> String {
    format!("CBOR ended inside {what}")
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.at.checked_add(n).ok_or_else(|| short("a length"))?;
        let slice = self.data.get(self.at..end).ok_or_else(|| short("a value"))?;
        self.at = end;
        Ok(slice)
    }

    fn argument(&mut self, info: u8) -> Result<u64, String> {
        Ok(match info {
            0..=23 => u64::from(info),
            24 => u64::from(self.take(1)?[0]),
            25 => u64::from(u16::from_be_bytes(self.take(2)?.try_into().map_err(|_| short("a number"))?)),
            26 => u64::from(u32::from_be_bytes(self.take(4)?.try_into().map_err(|_| short("a number"))?)),
            27 => u64::from_be_bytes(self.take(8)?.try_into().map_err(|_| short("a number"))?),
            _ => return Err("indefinite lengths are not taken".into()),
        })
    }

    fn length(&mut self, info: u8) -> Result<usize, String> {
        let n = self.argument(info)?;
        let n = usize::try_from(n).map_err(|_| "a length too large".to_string())?;
        if n > self.data.len() {
            return Err("a length longer than the data".into());
        }
        Ok(n)
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 16 {
            return Err("CBOR nested too deep".into());
        }
        let first = self.take(1)?[0];
        let (major, info) = (first >> 5, first & 31);
        Ok(match major {
            0 => Value::Int(i128::from(self.argument(info)?)),
            1 => Value::Int(-1 - i128::from(self.argument(info)?)),
            2 => {
                let n = self.length(info)?;
                Value::Bytes(self.take(n)?.to_vec())
            }
            3 => {
                let n = self.length(info)?;
                Value::Text(String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "CBOR text that is not UTF-8")?)
            }
            4 => {
                let n = self.length(info)?;
                let mut items = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    items.push(self.value(depth + 1)?);
                }
                Value::Array(items)
            }
            5 => {
                let n = self.length(info)?;
                let mut pairs = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    let k = self.value(depth + 1)?;
                    let v = self.value(depth + 1)?;
                    pairs.push((k, v));
                }
                Value::Map(pairs)
            }
            6 => {
                self.argument(info)?;
                self.value(depth + 1)?
            }
            _ => match info {
                20 => Value::Bool(false),
                21 => Value::Bool(true),
                22 | 23 => Value::Null,
                24 => {
                    self.take(1)?;
                    Value::Other
                }
                25 => {
                    self.take(2)?;
                    Value::Other
                }
                26 => {
                    self.take(4)?;
                    Value::Other
                }
                27 => {
                    self.take(8)?;
                    Value::Other
                }
                _ => Value::Other,
            },
        })
    }
}

/// The first value in `data`, and how many bytes it took.
///
/// # Errors
/// When `data` does not begin with a whole CBOR value moi reads.
pub fn decode(data: &[u8]) -> Result<(Value, usize), String> {
    let mut reader = Reader { data, at: 0 };
    let value = reader.value(0)?;
    Ok((value, reader.at))
}
