//! Checks on the linked Windows executable itself.
#![cfg(windows)]

/// Offset of `SizeOfStackReserve` in the PE32+ optional header.
const STACK_RESERVE: usize = 72;
/// PE signature plus COFF header, which precede the optional header.
const OPTIONAL_HEADER: usize = 24;

#[test]
fn main_thread_stack_fits_the_recursion_limit() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_mathcrab-app")).unwrap();
    let pe = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    let field = pe + OPTIONAL_HEADER + STACK_RESERVE;
    let reserve = u64::from_le_bytes(exe[field..field + 8].try_into().unwrap());
    assert!(reserve >= 16 * 1024 * 1024, "stack reserve is {reserve}");
}
