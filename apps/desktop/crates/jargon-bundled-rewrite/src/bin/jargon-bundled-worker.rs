fn main() {
    if !jargon_bundled_rewrite::is_worker_invocation()
        || jargon_bundled_rewrite::run_worker().is_err()
    {
        std::process::exit(1)
    }
}
