use std::fmt::{self, Write as _};

struct Scientific([u8; 32], usize);

impl fmt::Write for Scientific {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.1 + text.len();
        self.0
            .get_mut(self.1..end)
            .ok_or(fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.1 = end;
        Ok(())
    }
}

fn decimal_digits(mut value: u64, buf: &mut [u8; 20]) -> &str {
    let mut start = buf.len();
    loop {
        start -= 1;
        buf[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return std::str::from_utf8(&buf[start..]).expect("ASCII decimal digits");
        }
    }
}

// Compare the exact binary64 value with odd_decimal * 10^scale / 2.
// Factoring powers of two and five keeps this exact without a big-integer
// dependency or rounded floating-point comparisons.
fn is_decimal_midpoint(value: f64, mut odd_decimal: u64, scale: i32) -> bool {
    let bits = value.to_bits();
    let encoded_exponent = ((bits >> 52) & 0x7ff) as i32;
    let mut significand = bits & ((1u64 << 52) - 1);
    let exponent = if encoded_exponent == 0 {
        -1074
    } else {
        significand |= 1u64 << 52;
        encoded_exponent - 1023 - 52
    };
    let twos = significand.trailing_zeros();
    significand >>= twos;
    if exponent + twos as i32 != scale - 1 {
        return false;
    }
    if scale >= 0 {
        for _ in 0..scale {
            let Some(product) = odd_decimal.checked_mul(5) else {
                return false;
            };
            odd_decimal = product;
        }
    } else {
        for _ in scale..0 {
            if odd_decimal % 5 != 0 {
                return false;
            }
            odd_decimal /= 5;
        }
    }
    odd_decimal == significand
}

pub(crate) fn write_float(out: &mut String, value: f64) -> Result<(), String> {
    if !value.is_finite() {
        return Err("Non-finite float forbidden in RFC 8785 JCS".to_owned());
    }
    if value == 0.0 {
        out.push('0');
        return Ok(());
    }
    let magnitude = value.abs();
    let mut digits_buf = [0; 20];
    if magnitude <= 9_007_199_254_740_991.0 && magnitude.fract() == 0.0 {
        // Within the safe integer range, the exact decimal integer is also
        // the shortest round-trippable fixed-point representation.
        if value.is_sign_negative() {
            out.push('-');
        }
        out.push_str(decimal_digits(magnitude as u64, &mut digits_buf));
        return Ok(());
    }
    // Rust supplies a shortest round-trippable significand, but can choose the
    // odd upper decimal when two shortest decimals are equally close.
    let mut shortest = Scientific([0; 32], 0);
    write!(shortest, "{magnitude:e}").expect("shortest binary64 notation fits in 32 bytes");
    let shortest =
        std::str::from_utf8(&shortest.0[..shortest.1]).expect("ASCII scientific notation");
    let (mantissa, exponent) = shortest.split_once('e').expect("LowerExp has an exponent");
    let mut coefficient = 0u64;
    let mut digit_count = 0;
    for digit in mantissa.bytes().filter(|&byte| byte != b'.') {
        coefficient = coefficient * 10 + u64::from(digit - b'0');
        digit_count += 1;
    }
    let mut scale: i32 = exponent
        .parse::<i32>()
        .expect("LowerExp exponent is an integer")
        - digit_count
        + 1;
    if coefficient % 2 != 0 {
        if is_decimal_midpoint(magnitude, coefficient * 2 - 1, scale) {
            coefficient -= 1;
        } else if is_decimal_midpoint(magnitude, coefficient * 2 + 1, scale) {
            coefficient += 1;
        }
    }
    while coefficient % 10 == 0 {
        coefficient /= 10;
        scale += 1;
    }
    let digits = decimal_digits(coefficient, &mut digits_buf);
    let decimal_point = digits.len() as i32 + scale;
    if value.is_sign_negative() {
        out.push('-');
    }
    if decimal_point > 0 && decimal_point <= 21 {
        let point = decimal_point as usize;
        if point >= digits.len() {
            out.push_str(digits);
            out.extend(std::iter::repeat('0').take(point - digits.len()));
        } else {
            out.push_str(&digits[..point]);
            out.push('.');
            out.push_str(&digits[point..]);
        }
    } else if decimal_point <= 0 && decimal_point > -6 {
        out.push_str("0.");
        out.extend(std::iter::repeat('0').take((-decimal_point) as usize));
        out.push_str(digits);
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let exponent = decimal_point - 1;
        if exponent >= 0 {
            let _ = write!(out, "e+{exponent}");
        } else {
            let _ = write!(out, "e{exponent}");
        }
    }
    Ok(())
}
