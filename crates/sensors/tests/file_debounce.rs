use sensors::{PathDebounce, SecretClass, classify_file};
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn file_debounce_interval_is_200ms() {
    let mut debounce = PathDebounce::new(200);
    assert!(debounce.should_report());
    std::thread::sleep(Duration::from_millis(50));
    assert!(!debounce.should_report());
    std::thread::sleep(Duration::from_millis(150));
    assert!(debounce.should_report());
}

#[test]
fn file_classify_env_as_raw() {
    let path = PathBuf::from("/home/user/.env");
    assert_eq!(classify_file(&path), SecretClass::Raw);
}

#[test]
fn file_classify_config_as_d1() {
    let path = PathBuf::from("/home/user/config/settings.json");
    assert_eq!(classify_file(&path), SecretClass::D1);
}

#[test]
fn file_classify_unknown_as_incident() {
    let path = PathBuf::from("/home/user/random.txt");
    assert_eq!(classify_file(&path), SecretClass::Incident);
}
