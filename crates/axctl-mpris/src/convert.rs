use axctl_protocol::f64_value;
use serde_json::{Map, Value};
use zbus::wire::Variant;

pub const ERR_UNSUPPORTED: &str = "MPRIS operation not supported";

fn type_name(variant: &Variant<'_>) -> &'static str {
    match variant {
        Variant::U8(_) => "uint8",
        Variant::Bool(_) => "bool",
        Variant::I16(_) => "int16",
        Variant::U16(_) => "uint16",
        Variant::I32(_) => "int32",
        Variant::U32(_) => "uint32",
        Variant::I64(_) => "int64",
        Variant::U64(_) => "uint64",
        Variant::F64(_) => "float64",
        Variant::Str(_) => "string",
        Variant::Signature(_) => "Signature",
        Variant::ObjectPath(_) => "ObjectPath",
        Variant::Variant(_) => "Variant",
        Variant::Array(_) => "Array",
        Variant::Dict(_) => "Dict",
        Variant::Structure(_) => "Structure",
        #[cfg(unix)]
        Variant::Fd(_) => "Fd",
    }
}

fn key_to_string(variant: &Variant<'_>) -> String {
    match variant {
        Variant::Str(s) => s.to_string(),
        Variant::U8(v) => v.to_string(),
        Variant::Bool(v) => v.to_string(),
        Variant::I16(v) => v.to_string(),
        Variant::U16(v) => v.to_string(),
        Variant::I32(v) => v.to_string(),
        Variant::U32(v) => v.to_string(),
        Variant::I64(v) => v.to_string(),
        Variant::U64(v) => v.to_string(),
        Variant::F64(v) => v.to_string(),
        Variant::ObjectPath(p) => p.to_string(),
        Variant::Signature(s) => s.to_string(),
        _ => format!("{:?}", variant.value_signature()),
    }
}

/// Converts a D-Bus variant to JSON, mirroring Go's `jsonValue`:
/// maps become objects, slices arrays, ObjectPath/Signature strings,
/// non-finite floats are an error.
pub fn variant_to_json(variant: &Variant<'_>) -> Result<Value, String> {
    match variant {
        Variant::U8(v) => Ok(Value::from(*v)),
        Variant::Bool(v) => Ok(Value::Bool(*v)),
        Variant::I16(v) => Ok(Value::from(*v)),
        Variant::U16(v) => Ok(Value::from(*v)),
        Variant::I32(v) => Ok(Value::from(*v)),
        Variant::U32(v) => Ok(Value::from(*v)),
        Variant::I64(v) => Ok(Value::from(*v)),
        Variant::U64(v) => Ok(Value::from(*v)),
        Variant::F64(v) => {
            if !v.is_finite() {
                return Err(format!("MPRIS metadata contains non-finite number {v}"));
            }
            Ok(f64_value(*v))
        }
        Variant::Str(s) => Ok(Value::String(s.to_string())),
        Variant::Signature(s) => Ok(Value::String(s.to_string())),
        Variant::ObjectPath(p) => Ok(Value::String(p.to_string())),
        Variant::Variant(inner) => variant_to_json(inner),
        Variant::Array(array) => {
            let mut items = Vec::with_capacity(array.len());
            for item in array.inner() {
                items.push(variant_to_json(item)?);
            }
            Ok(Value::Array(items))
        }
        Variant::Dict(dict) => {
            let mut map = Map::new();
            for (key, value) in dict.iter() {
                map.insert(key_to_string(key), variant_to_json(value)?);
            }
            Ok(Value::Object(map))
        }
        Variant::Structure(structure) => {
            let mut items = Vec::with_capacity(structure.fields().len());
            for field in structure.fields() {
                items.push(variant_to_json(field)?);
            }
            Ok(Value::Array(items))
        }
        #[cfg(unix)]
        Variant::Fd(_) => Err("MPRIS metadata contains unsupported fd value".to_string()),
    }
}

pub(crate) fn variant_type_error(name: &str, variant: &Variant<'_>) -> String {
    format!("invalid MPRIS {name} property type: {}", type_name(variant))
}

/// Typed property extraction helpers over a raw Variant.
pub(crate) fn as_string(variant: &Variant<'_>) -> Option<String> {
    match variant {
        Variant::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

pub(crate) fn as_bool(variant: &Variant<'_>) -> Option<bool> {
    match variant {
        Variant::Bool(b) => Some(*b),
        _ => None,
    }
}

pub(crate) fn as_f64(variant: &Variant<'_>) -> Option<f64> {
    match variant {
        Variant::F64(v) => Some(*v),
        _ => None,
    }
}

pub(crate) fn as_i64(variant: &Variant<'_>) -> Option<i64> {
    match variant {
        Variant::I64(v) => Some(*v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_values_match_go_formatting() {
        assert_eq!(
            variant_to_json(&Variant::F64(60.0)).unwrap().to_string(),
            "60"
        );
        assert_eq!(
            variant_to_json(&Variant::F64(1.25)).unwrap().to_string(),
            "1.25"
        );
        assert!(variant_to_json(&Variant::F64(f64::NAN)).is_err());
    }
}
