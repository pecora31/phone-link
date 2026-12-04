fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/transfile.ico");
        res.compile().expect("Failed to compile Windows icon resource");
    }
}
