//! Preserve JSON number spellings at measurement boundaries. Only numeric
//! inputs use this decoder. Strings, nulls and integer-typed settings keep
//! their JSON types, and serde_json still checks JSON syntax and escaping.
use serde::de::Error as _;
use serde_json::{Error, Number, Result, Value, value::RawValue};
use std::collections::BTreeMap;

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
        b'{' => {
            let fields: BTreeMap<String, &RawValue> = serde_json::from_str(text)?;
            fields
                .into_iter()
                .map(|(key, item)| Ok((key, decode(item, depth + 1)?)))
                .collect::<Result<_>>()
                .map(Value::Object)
        }
        b'-' | b'0'..=b'9' => number(text).map(Value::Number),
        _ => serde_json::from_str(text),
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
