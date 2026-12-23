fn main() {
    pkg_config::Config::new()
        .probe("mpv")
        .expect("libmpv-dev must be installed (sudo apt install libmpv-dev)");
    pkg_config::Config::new()
        .probe("epoxy")
        .expect("libepoxy-dev / libgtk-4-dev must be installed");
}
