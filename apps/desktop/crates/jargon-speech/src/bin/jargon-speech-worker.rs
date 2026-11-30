fn main() {
    if !jargon_speech::is_worker_invocation() {
        std::process::exit(2);
    }
    if jargon_speech::run_worker().is_err() {
        std::process::exit(1);
    }
}
