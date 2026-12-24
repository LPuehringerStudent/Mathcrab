//! Identities that write one function in terms of others, as formulas in the
//! arguments `$x` and `$y`. The engine's `atan2(y, x)` starts with the ordinate.

use super::{RewriteTarget as Target, contains_imaginary};
use crate::expr::{BuiltinFunction as F, SymbolicExpr, SymbolicFunction};

/// Form of `function(args)` in the family of `target`, when it has one.
pub(super) fn formula(
    target: Target,
    function: &SymbolicFunction,
    args: &[SymbolicExpr],
) -> Option<&'static str> {
    match (function, args) {
        (SymbolicFunction::Builtin(builtin), [x]) => match builtin {
            F::Exp if contains_imaginary(x) => imaginary_exponential(target),
            _ => builtin_formula(target, *builtin),
        },
        (SymbolicFunction::Builtin(F::Atan2), [_, _]) => match target {
            Target::Arg => Some("arg($y + i*$x)"),
            _ => None,
        },
        (SymbolicFunction::Named(name), _) => named_formula(target, name.as_str(), args.len()),
        _ => None,
    }
}

fn imaginary_exponential(target: Target) -> Option<&'static str> {
    Some(match target {
        Target::SinCos => "cos(-i*$x) + i*sin(-i*$x)",
        Target::Tan => "(1 + i*tan(-i*$x/2))/(1 - i*tan(-i*$x/2))",
        Target::Cot => "(cot(-i*$x/2) + i)/(cot(-i*$x/2) - i)",
        _ => return builtin_formula(target, F::Exp),
    })
}

fn builtin_formula(target: Target, function: F) -> Option<&'static str> {
    Some(match (target, function) {
        (Target::Exp, F::Tanh) => "(exp(2*$x) - 1)/(exp(2*$x) + 1)",

        (Target::SinCos, F::Tan) => "sin($x)/cos($x)",
        (Target::SinCos, F::Cot) => "cos($x)/sin($x)",
        (Target::SinCos, F::Sec) => "1/cos($x)",
        (Target::SinCos, F::Csc) => "1/sin($x)",
        (Target::SinCos, F::Exp) => "cos(i*$x) - i*sin(i*$x)",
        (Target::SinCos, F::Sinh) => "-i*sin(i*$x)",
        (Target::SinCos, F::Cosh) => "cos(i*$x)",
        (Target::SinCos, F::Tanh) => "-i*sin(i*$x)/cos(i*$x)",

        (Target::SinhCosh, F::Exp) => "sinh($x) + cosh($x)",
        (Target::SinhCosh, F::Tanh) => "sinh($x)/cosh($x)",
        (Target::SinhCosh, F::Sin) => "-i*sinh(i*$x)",
        (Target::SinhCosh, F::Cos) => "cosh(i*$x)",
        (Target::SinhCosh, F::Tan) => "-i*sinh(i*$x)/cosh(i*$x)",

        (Target::Sinh, F::Exp) => "sinh($x) + 2*sinh($x/2)^2 + 1",
        (Target::Sinh, F::Cosh) => "2*sinh($x/2)^2 + 1",

        (Target::Cot, F::Sin) => "2*cot($x/2)/(cot($x/2)^2 + 1)",
        (Target::Cot, F::Cos) => "(cot($x/2)^2 - 1)/(cot($x/2)^2 + 1)",
        (Target::Cot, F::Tan) => "1/cot($x)",
        (Target::Cot, F::Sec) => "(cot($x/2)^2 + 1)/(cot($x/2)^2 - 1)",
        (Target::Cot, F::Csc) => "(cot($x/2)^2 + 1)/(2*cot($x/2))",

        (Target::Coth, F::Sinh) => "2*coth($x/2)/(coth($x/2)^2 - 1)",
        (Target::Coth, F::Cosh) => "(coth($x/2)^2 + 1)/(coth($x/2)^2 - 1)",
        (Target::Coth, F::Tanh) => "1/coth($x)",
        (Target::Coth, F::Exp) => "(coth($x/2) + 1)/(coth($x/2) - 1)",

        (Target::Tanh, F::Exp) => "(1 + tanh($x/2))/(1 - tanh($x/2))",

        (Target::Asin, F::Acos) => "pi/2 - asin($x)",
        (Target::Asin, F::Atan) => "asin($x/sqrt($x^2 + 1))",
        (Target::Acos, F::Asin) => "pi/2 - acos($x)",
        (Target::Acos, F::Atan) => "pi/2 - acos($x/sqrt($x^2 + 1))",
        (Target::Atan, F::Asin) => "2*atan($x/(sqrt(1 - $x^2) + 1))",
        (Target::Atan, F::Acos) => "pi/2 - 2*atan($x/(sqrt(1 - $x^2) + 1))",
        (Target::Acot, F::Atan) => "pi/2 - acot($x)",
        (Target::Acot, F::Asin) => "pi/2 - acot($x/sqrt(1 - $x^2))",
        (Target::Acot, F::Acos) => "acot($x/sqrt(1 - $x^2))",
        (Target::Atan2, F::Atan) => "atan2($x, 1)",

        (Target::Ln, F::Log10) => "ln($x)/ln(10)",
        (Target::Ln, F::Log2) => "ln($x)/ln(2)",
        (Target::Log, F::Ln) => "log($x)/log(e)",
        (Target::Log, F::Log2) => "log($x)/log(2)",

        (Target::Sign, F::Heaviside) => "sign($x)/2 + 1/2",
        (Target::Heaviside, F::Sign) => "2*Φ($x) - 1",
        _ => return None,
    })
}

/// Functions that the engine carries by name only.
fn named_formula(target: Target, name: &str, arity: usize) -> Option<&'static str> {
    Some(match (target, name, arity) {
        (Target::Gamma, "fact" | "factorial", 1) => "Γ($x + 1)",
        (Target::Gamma, "combin", 2) => "Γ($x + 1)/(Γ($y + 1)*Γ($x - $y + 1))",
        (Target::Gamma, "permut", 2) => "Γ($x + 1)/Γ($x - $y + 1)",
        (Target::Factorial, "Γ" | "gamma", 1) => "factorial($x - 1)",
        (Target::Factorial, "combin", 2) => "factorial($x)/(factorial($y)*factorial($x - $y))",
        (Target::Factorial, "permut", 2) => "factorial($x)/factorial($x - $y)",
        (Target::Exp, "coth", 1) => "(exp($x) + exp(-$x))/(exp($x) - exp(-$x))",
        (Target::Exp, "sech", 1) => "2/(exp($x) + exp(-$x))",
        (Target::Exp, "csch", 1) => "2/(exp($x) - exp(-$x))",
        (Target::SinhCosh, "coth", 1) => "cosh($x)/sinh($x)",
        (Target::SinhCosh, "sech", 1) => "1/cosh($x)",
        (Target::SinhCosh, "csch", 1) => "1/sinh($x)",
        (Target::Tanh, "coth", 1) => "1/tanh($x)",
        (Target::Atan, "acot", 1) => "pi/2 - atan($x)",
        (Target::Atan2, "arg", 1) => "atan2(Im($x), Re($x))",
        _ => return None,
    })
}
