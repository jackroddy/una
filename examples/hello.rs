fn main() {
    let app = una::App::new("hello").unwrap();
    let mut count = 0;
    app.run(|ui| {
        ui.column(|ui| {
            ui.label(&format!("clicked {count} times"));
            if ui.button("Click").clicked {
                count += 1;
            }
        });
    });
}
