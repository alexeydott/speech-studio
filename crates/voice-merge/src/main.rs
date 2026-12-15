mod adapter;
mod cli;
mod gguf;
mod math;
mod output;

#[derive(Debug)]
pub struct Tensor {
    pub name: String,
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<f32>,
}

#[derive(Debug)]
pub struct Pair {
    pub target: String,
    pub a: Tensor,
    pub b: Tensor,
    pub alpha: f32,
    pub rs: bool,
}

fn main() -> std::process::ExitCode {
    match cli::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
