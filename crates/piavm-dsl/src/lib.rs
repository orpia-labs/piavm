//! Native PiaScript lexer and parser compiling into PiaVM IR and bytecode.

pub mod lexer;
pub mod parser;

use piavm_abi::Diagnostic;
use piavm_ir::{BytecodeProgram, Program};

/// Parses native PiaScript source into PiaVM IR.
pub fn parse(source: &str) -> Result<Program, Vec<Diagnostic>> {
    let tokens = lexer::tokenize(source)?;
    parser::parse_tokens(&tokens)
}

/// Parses, validates, and compiles native PiaScript source to bytecode.
pub fn compile(source: &str) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let program = parse(source)?;
    piavm_ir::compile(&program)
}
