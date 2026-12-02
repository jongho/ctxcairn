//! Small program tests use as "the helper git calls". In the app, the app itself does this job.

fn main() {
    ctxcairn_session::run_askpass_helper();
    std::process::exit(2);
}
