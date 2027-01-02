//! Preserve JSON number spellings at measurement boundaries. Only numeric
//! inputs use this decoder. Strings, nulls and integer-typed settings keep
//! their JSON types, and serde_json still checks JSON syntax and escaping.
use serde::Deserializer as _;
use serde::de::{Error as _, MapAccess, Visitor};
use serde::{Serialize, Serializer};
use serde_json::{Error, Number, Result, Value, value::RawValue};
use std::borrow::Borrow;

/// Compare a parsed large number with the digits actually supplied. For
/// example, 9007199254740993.0 and 9.007199254740993e15 must be checked
/// just like the integer spelling. Removing the decimal point and outer
/// zeroes avoids expanding a user-supplied exponent. Short scientific
/// measurements (e.g. 1e50) do not specify individual integer units.
pub(crate) fn loses_large_digits(raw: &str, value: f64) -> bool {
    if value.abs() < 9_007_199_254_740_992. {
        return false;
    }
    let (mantissa, scientific) = raw
        .split_once(['e', 'E'])
        .map_or((raw, false), |(m, _)| (m, true));
    let digits = mantissa.trim_start_matches(['-', '+']).replace('.', "");
    let significant = digits.trim_matches('0');
    if scientific && significant.len() < 16 {
        return false;
    }
    format!("{:.0}", value.abs()).trim_end_matches('0') != significant
}

pub fn numeric_tool(id: &str) -> bool {
    ["stats.", "r.survival.", "data.", "figure"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// A short float spelling may round back to the right binary64 value but
/// state the wrong integer units. Keep all digits in this case only. The
/// decimal suffix preserves the distinction from integer-only settings.
fn exact_decimal(n: &Number) -> Option<String> {
    let value = n.as_f64()?;
    (n.is_f64()
        && value.abs() >= 9_007_199_254_740_992.
        && loses_large_digits(&n.to_string(), value))
    .then(|| format!("{value:.0}.0"))
}

pub fn number_text(n: &Number) -> String {
    exact_decimal(n).unwrap_or_else(|| n.to_string())
}

/// Use only at a JSON boundary. Converting back to a Value would discard
/// the spelling before the request or reusable file reaches its reader.
pub struct MeasurementJson<T> {
    value: T,
    enabled: bool,
}

impl<T: Borrow<Value>> MeasurementJson<T> {
    pub fn new(value: T) -> Self {
        Self {
            value,
            enabled: true,
        }
    }

    pub fn report(value: T) -> Self {
        let enabled = ["action", "tool_id"].iter().any(|key| {
            value
                .borrow()
                .get(*key)
                .and_then(Value::as_str)
                .is_some_and(numeric_tool)
        });
        Self { value, enabled }
    }
}

impl<T: Borrow<Value>> Serialize for MeasurementJson<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let v = self.value.borrow();
        if !self.enabled {
            return v.serialize(serializer);
        }
        match v {
            Value::Array(a) => serializer.collect_seq(a.iter().map(MeasurementJson::new)),
            Value::Object(m) => {
                serializer.collect_map(m.iter().map(|(k, v)| (k, MeasurementJson::new(v))))
            }
            Value::Number(n) => match exact_decimal(n) {
                Some(s) => RawValue::from_string(s)
                    .map_err(serde::ser::Error::custom)?
                    .serialize(serializer),
                None => n.serialize(serializer),
            },
            _ => v.serialize(serializer),
        }
    }
}

pub fn parse(text: &str) -> Result<Value> {
    decode(serde_json::from_str(text)?, 0)
}

fn decode(raw: &RawValue, depth: usize) -> Result<Value> {
    // Each subtree is borrowed separately. Retain serde_json's default
    // nesting limit across those calls.
    let text = raw.get();
    match text.as_bytes()[0] {
        b'[' | b'{' if depth >= 127 => Err(Error::custom("JSON 嵌套层数过多。")),
        b'[' => {
            let values: Vec<&RawValue> = serde_json::from_str(text)?;
            values
                .into_iter()
                .map(|item| decode(item, depth + 1))
                .collect::<Result<_>>()
                .map(Value::Array)
        }
        b'{' => serde_json::Deserializer::from_str(text).deserialize_map(Fields(depth + 1)),
        b'-' | b'0'..=b'9' => number(text).map(Value::Number),
        _ => serde_json::from_str(text),
    }
}

// Collecting into a map first would silently overwrite earlier observations.
// Compare decoded keys so escaped spellings cannot hide a duplicate.
struct Fields(usize);

impl<'de> Visitor<'de> for Fields {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON object with unique field names")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> std::result::Result<Value, M::Error> {
        let mut object = serde_json::Map::new();
        while let Some(key) = fields.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(M::Error::custom("同一对象中的字段名不能重复。"));
            }
            let item = fields.next_value::<&'de RawValue>()?;
            object.insert(key, decode(item, self.0).map_err(M::Error::custom)?);
        }
        Ok(Value::Object(object))
    }
}

fn number(text: &str) -> Result<Number> {
    let invalid = || Error::custom("数值超出可计算范围或精度不足，请核对数值列。");
    let value = text.parse::<f64>().map_err(|_| invalid())?;
    if !value.is_finite()
        || (value == 0.
            && text
                .split(['e', 'E'])
                .next()
                .unwrap_or_default()
                .bytes()
                .any(|b| matches!(b, b'1'..=b'9')))
        || loses_large_digits(text, value)
    {
        return Err(invalid());
    }
    // Event flags, counts and seeds require a JSON integer. Preserve -0 as
    // a float as serde_json does. Decimal tokens round only once, here.
    if !text.contains(['.', 'e', 'E']) && text != "-0" {
        if let Ok(n) = text.parse::<u64>() {
            return Ok(n.into());
        }
        if let Ok(n) = text.parse::<i64>() {
            return Ok(n.into());
        }
    }
    Number::from_f64(value).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn measurement_json_is_reusable_without_weakening_input_checks() {
        let raw = r#"{"action":"figure.workflow","output":{"spec":{"values":[1000000000000000128.0,-18446744073709551616.0,1e50,null,-0.0,3,3.0,"1000000000000000128.0"]}}}"#;
        let data = parse(raw).unwrap();
        let text = serde_json::to_string_pretty(&MeasurementJson::report(&data)).unwrap();
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed, data);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), data);
        let values = &parsed["output"]["spec"]["values"];
        assert!(
            values[0].is_f64()
                && values[1].is_f64()
                && values[4].as_f64().unwrap().is_sign_negative()
        );
        assert!(values[5].is_u64() && values[6].is_f64());
        for bad in [
            "1000000000000000100.0",
            "1.0000000000000001e+18",
            "9007199254740993",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let unrelated = json!({"action":"standard.citation.ama","number":values[0]});
        assert_eq!(
            serde_json::to_string(&MeasurementJson::report(&unrelated)).unwrap(),
            unrelated.to_string()
        );
    }

    #[test]
    fn numbers_are_validated_without_reading_quoted_text_as_data() {
        for bad in [
            "9007199254740993",
            "-9007199254740993.0",
            "9.007199254740993e15",
            "-90071992547409930E-1",
            "1e-999",
            "-1e-999",
            "1e999",
            "01",
            "1.",
            "+1",
            "NaN",
        ] {
            assert!(
                parse(&format!(r#"{{"data":[0.1,{bad}]}}"#)).is_err(),
                "{bad}"
            );
        }
        let v = parse(r#"{"x":[0.1,-0.1,0,1,1.0,-0,-0.0e100,5e-324,1e50,9007199254740992,-9007199254740992,1.0000000000000002e16],"label":"1e-999 \"9007199254740993\"","extra":["-0.1",true,null]}"#).unwrap();
        assert_eq!(
            v["x"],
            json!([
                0.1,
                -0.1,
                0,
                1,
                1.0,
                -0.0,
                -0.0,
                f64::from_bits(1),
                1e50,
                9007199254740992_u64,
                -9007199254740992_i64,
                10000000000000002.
            ])
        );
        assert_eq!(v["label"], r#"1e-999 "9007199254740993""#);
        assert_eq!(v["extra"], json!(["-0.1", true, null]));
        assert!(v["x"][3].is_u64() && v["x"][4].is_f64());
        assert!(v["x"][5].as_f64().unwrap().is_sign_negative());
        assert!(parse(&format!("{}0{}", "[".repeat(128), "]".repeat(128))).is_err());
    }
}
