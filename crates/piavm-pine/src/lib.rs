//! Clean-room Pine Script v5/v6 subset frontend compiling into PiaVM IR and bytecode.

pub mod lexer;
pub mod parser;

use piavm_abi::Diagnostic;
use piavm_ir::{BytecodeProgram, Program};

/// Parses a Pine Script v5/v6 subset source into PiaVM IR.
pub fn parse(source: &str) -> Result<Program, Vec<Diagnostic>> {
    let tokens = lexer::tokenize(source)?;
    parser::parse_tokens(&tokens)
}

/// Parses, validates, and compiles a Pine Script v5/v6 subset source to PiaVM bytecode.
pub fn compile(source: &str) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let program = parse(source)?;
    piavm_ir::compile(&program)
}
