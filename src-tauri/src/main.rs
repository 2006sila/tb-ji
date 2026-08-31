// The desktop pet is a GUI application in both debug and release builds.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
  app_lib::run();
}
