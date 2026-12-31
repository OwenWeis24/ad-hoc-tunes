//! Plain arithmetic for the innermost loops. On most processors the versions of
//! the standard library are calls of functions, which cost more than all the rest.

/// For numbers of up to nine digits.
pub fn floor(x: f32) -> f32 {
    let whole = x as i32 as f32;
    if whole > x { whole - 1.0 } else { whole }
}

/// What is above the next lower whole number, from 0.0 up to 1.0.
pub fn part(x: f32) -> f32 {
    x - floor(x)
}

pub fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_agree_with_the_standard_library() {
        for n in -4000..4000 {
            let x = n as f32 * 0.37;
            assert_eq!(floor(x), x.floor(), "{x}");
            assert!((part(x) - x.rem_euclid(1.0)).abs() < 1e-3, "{x}");
            assert!((length(x, 3.0) - x.hypot(3.0)).abs() < 1e-3, "{x}");
        }
        for whole in [-2.0, -1.0, 0.0, 1.0, 7.0] {
            assert_eq!((floor(whole), part(whole)), (whole, 0.0));
        }
    }
}
