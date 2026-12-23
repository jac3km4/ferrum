//! Built-in pure Tier-A Daedalus intrinsics (stateless, zero ECS touch).

use crate::error::VmError;
use crate::vm::VmValue;

/// Deterministic xorshift32 PRNG state for `Hlp_Random`.
#[derive(Clone, Copy, Debug)]
pub struct VmRng(u32);

impl Default for VmRng {
    fn default() -> Self {
        Self(0x9E37_79B9)
    }
}

impl VmRng {
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    pub fn next_bound(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            0
        } else {
            (self.next_u32() % (bound as u32)).cast_signed()
        }
    }
}

/// Attempts to handle a pure stateless Daedalus intrinsic by ASCII-case-insensitive name.
/// Returns `Ok(Some(val))` if handled, `Ok(None)` if the external should be forwarded to the host.
pub fn try_invoke_intrinsic(
    name: &str,
    args: &[VmValue],
    rng: &mut VmRng,
) -> Result<Option<VmValue>, VmError> {
    let upper = name.to_ascii_uppercase();
    let result = match upper.as_str() {
        "INTTOSTRING" => {
            let v = arg_int(args, 0);
            VmValue::String(v.to_string())
        }
        "FLOATTOSTRING" => {
            let v = arg_float(args, 0);
            VmValue::String(format!("{v}"))
        }
        "INTTOFLOAT" => {
            let v = arg_int(args, 0);
            VmValue::Float(v as f32)
        }
        "FLOATTOINT" => {
            let v = arg_float(args, 0);
            VmValue::Int(v as i32)
        }
        "CONCATSTRINGS" => {
            let a = arg_str(args, 0);
            let b = arg_str(args, 1);
            let mut out = String::with_capacity(a.len() + b.len());
            out.push_str(a);
            out.push_str(b);
            VmValue::String(out)
        }
        "HLP_STRCMP" => {
            let a = arg_str(args, 0);
            let b = arg_str(args, 1);
            VmValue::Int(i32::from(a.eq_ignore_ascii_case(b)))
        }
        "HLP_RANDOM" => {
            let bound = arg_int(args, 0);
            VmValue::Int(rng.next_bound(bound))
        }
        "PRINTDEBUG" | "PRINTDEBUGCH" | "PRINTDEBUGINST" | "PRINTDEBUGINSTCH" => VmValue::Void,
        _ => return Ok(None),
    };
    Ok(Some(result))
}

fn arg_int(args: &[VmValue], idx: usize) -> i32 {
    match args.get(idx) {
        Some(VmValue::Int(v)) => *v,
        Some(VmValue::Float(f)) => f.to_bits().cast_signed(),
        _ => 0,
    }
}

fn arg_float(args: &[VmValue], idx: usize) -> f32 {
    match args.get(idx) {
        Some(VmValue::Float(f)) => *f,
        Some(VmValue::Int(v)) => f32::from_bits(v.cast_unsigned()),
        _ => 0.0,
    }
}

fn arg_str(args: &[VmValue], idx: usize) -> &str {
    match args.get(idx) {
        Some(VmValue::String(s)) => s.as_str(),
        _ => "",
    }
}
