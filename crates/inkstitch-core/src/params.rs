//! Typed access to an object's Ink/Stitch parameters, mirroring the
//! `get_*_param` helpers of `EmbroideryElement` (including the rule that
//! parameters whose name ends in `_mm` are converted to pixels).

use crate::design::SourceObject;
use crate::geom::PIXELS_PER_MM;

pub trait ParamAccess {
    fn raw_param(&self, name: &str) -> Option<&str>;

    /// Trimmed, non-empty value.
    fn get_param(&self, name: &str) -> Option<&str> {
        self.raw_param(name).map(str::trim).filter(|s| !s.is_empty())
    }

    fn get_str_param<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.get_param(name).unwrap_or(default)
    }

    fn get_boolean_param(&self, name: &str, default: bool) -> bool {
        match self.get_param(name) {
            None => default,
            Some(v) => matches!(v.to_ascii_lowercase().as_str(), "yes" | "y" | "true" | "t" | "1"),
        }
    }

    /// `None` when the parameter is unset or unparsable and there is no default.
    fn get_float_param(&self, name: &str, default: Option<f64>) -> Option<f64> {
        let value = match self.get_param(name).map(parse_python_float) {
            Some(Some(v)) => Some(v),
            _ => default,
        }?;
        Some(if name.ends_with("_mm") { value * PIXELS_PER_MM } else { value })
    }

    /// Float parameter with a default, in pixels if the name ends in `_mm`.
    fn float_param(&self, name: &str, default: f64) -> f64 {
        self.get_float_param(name, Some(default)).unwrap_or(default)
    }

    fn get_int_param(&self, name: &str, default: Option<i64>) -> Option<i64> {
        let value = match self.get_param(name) {
            None => default?,
            Some(v) => match v.parse::<i64>() {
                Ok(v) => v,
                // Python: int("1.5") raises -> the *raw default* is returned unscaled.
                Err(_) => return default,
            },
        };
        Some(if name.ends_with("_mm") { (value as f64 * PIXELS_PER_MM) as i64 } else { value })
    }

    fn int_param(&self, name: &str, default: i64) -> i64 {
        self.get_int_param(name, Some(default)).unwrap_or(default)
    }

    /// One or two whitespace-separated floats; a single value is duplicated.
    fn get_split_float_param(&self, name: &str, default: (f64, f64)) -> (f64, f64) {
        let raw = self.get_param(name).unwrap_or("");
        let parts: Vec<&str> = raw.split_whitespace().collect();
        match parts.len() {
            0 => default,
            1 => parse_python_float(parts[0]).map(|a| (a, a)).unwrap_or(default),
            _ => match (parse_python_float(parts[0]), parse_python_float(parts[1])) {
                (Some(a), Some(b)) => (a, b),
                _ => default,
            },
        }
    }

    fn get_split_mm_param_as_px(&self, name: &str, default: (f64, f64)) -> (f64, f64) {
        let (a, b) = self.get_split_float_param(name, default);
        (a * PIXELS_PER_MM, b * PIXELS_PER_MM)
    }

    /// Space-separated floats (`get_multiple_float_param`), scaled if `_mm`.
    fn get_multiple_float_param(&self, name: &str, default: &str) -> Vec<f64> {
        let raw = self.get_param(name).unwrap_or(default);
        let parsed: Option<Vec<f64>> = raw.split(' ').filter(|s| !s.is_empty()).map(parse_python_float).collect();
        let mut values = parsed.unwrap_or_else(|| vec![parse_python_float(default).unwrap_or(0.0)]);
        if name.ends_with("_mm") {
            for v in &mut values {
                *v *= PIXELS_PER_MM;
            }
        }
        values
    }

    fn get_multiple_int_param(&self, name: &str, default: &str) -> Vec<f64> {
        let raw = self.get_param(name).unwrap_or(default);
        let parsed: Result<Vec<i64>, _> = raw.split(' ').filter(|s| !s.is_empty()).map(|s| s.parse::<i64>()).collect();
        let values = parsed.unwrap_or_else(|_| vec![default.parse::<i64>().unwrap_or(0)]);
        let k = if name.ends_with("_mm") { PIXELS_PER_MM } else { 1.0 };
        values.into_iter().map(|v| v as f64 * k).collect()
    }
}

/// Parse like Python's `float()` for the inputs that occur in practice.
pub fn parse_python_float(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    s.parse::<f64>().ok()
}

impl ParamAccess for SourceObject {
    fn raw_param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }
}

impl ParamAccess for crate::design::Marker {
    fn raw_param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }
}
