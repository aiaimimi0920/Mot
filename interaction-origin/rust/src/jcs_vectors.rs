use crate::jcs::{canonicalize_utf8, parse_strict_json, JsonValue};

// RFC 8785 Appendix B, finite rows, shared with the Godot engine regressions.
const VECTORS: &[(u64, &str)] = &[
    (0x0000000000000000, "0"),
    (0x8000000000000000, "0"),
    (0x0000000000000001, "5e-324"),
    (0x8000000000000001, "-5e-324"),
    (0x7fefffffffffffff, "1.7976931348623157e+308"),
    (0xffefffffffffffff, "-1.7976931348623157e+308"),
    (0x4340000000000000, "9007199254740992"),
    (0xc340000000000000, "-9007199254740992"),
    (0x4430000000000000, "295147905179352830000"),
    (0x44b52d02c7e14af5, "9.999999999999997e+22"),
    (0x44b52d02c7e14af6, "1e+23"),
    (0x44b52d02c7e14af7, "1.0000000000000001e+23"),
    (0x444b1ae4d6e2ef4e, "999999999999999700000"),
    (0x444b1ae4d6e2ef4f, "999999999999999900000"),
    (0x444b1ae4d6e2ef50, "1e+21"),
    (0x3eb0c6f7a0b5ed8c, "9.999999999999997e-7"),
    (0x3eb0c6f7a0b5ed8d, "0.000001"),
    (0x41b3de4355555553, "333333333.3333332"),
    (0x41b3de4355555554, "333333333.33333325"),
    (0x41b3de4355555555, "333333333.3333333"),
    (0x41b3de4355555556, "333333333.3333334"),
    (0x41b3de4355555557, "333333333.33333343"),
    (0xbecbf647612f3696, "-0.0000033333333333333333"),
    (0x43143ff3c1cb0959, "1424953923781206.2"),
];

#[test]
fn rfc8785_appendix_b_binary64_vectors_and_parse_roundtrip() {
    assert_eq!(VECTORS.len(), 24);
    for &(bits, expected) in VECTORS {
        let value = f64::from_bits(bits);
        let canonical = canonicalize_utf8(&JsonValue::Float(value)).unwrap();
        assert_eq!(canonical, expected, "binary64 {bits:016x}");
        let parsed = parse_strict_json(&canonical).unwrap();
        let parsed_number = parsed.as_f64().unwrap();
        if value == 0.0 {
            // JCS intentionally normalizes both signed zero encodings.
            assert_eq!(parsed_number.to_bits(), 0);
        } else {
            assert_eq!(parsed_number.to_bits(), bits, "roundtrip {bits:016x}");
        }
        assert_eq!(canonicalize_utf8(&parsed).unwrap(), expected);
    }
}

#[test]
fn decimal_midpoints_choose_even_for_both_signs_and_adjacent_values() {
    for (value, expected) in [
        (1424953923781206.25, "1424953923781206.2"),
        (-1424953923781206.25, "-1424953923781206.2"),
        (1424953923781206.75, "1424953923781206.8"),
        (-1424953923781206.75, "-1424953923781206.8"),
    ] {
        let canonical = canonicalize_utf8(&JsonValue::Float(value)).unwrap();
        assert_eq!(canonical, expected);
        assert_eq!(parse_strict_json(&canonical).unwrap().as_f64(), Some(value));
    }
    let center = 1424953923781206.25f64.to_bits();
    for bits in center - 8..=center + 8 {
        let value = f64::from_bits(bits);
        let canonical = canonicalize_utf8(&JsonValue::Float(value)).unwrap();
        assert_eq!(
            parse_strict_json(&canonical)
                .unwrap()
                .as_f64()
                .unwrap()
                .to_bits(),
            bits
        );
    }
}
