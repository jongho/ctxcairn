//! Small helper-only program. The app plays the helper itself, so this isn't needed in the shipped build;
//! tests use it as "the program git calls".

fn main() {
    ctxcairn_write::askpass::maybe_run_helper();
    // Nothing to do unless invoked as the helper.
    std::process::exit(2);
}
