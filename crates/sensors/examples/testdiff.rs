use std::collections::HashSet;

fn main() {
    let last_toml = r#"[server]
host = "localhost"
port = 8080"#;
    let current_toml = r#"[server]
host = "0.0.0.0"

[database]"#;

    let last_table: toml::Value = match toml::from_str(last_toml) {
        Ok(v) => v,
        Err(_) => toml::Value::Table(toml::Table::new()),
    };
    let current_table: toml::Value = match toml::from_str(current_toml) {
        Ok(v) => v,
        Err(_) => toml::Value::Table(toml::Table::new()),
    };

    let last_keys = last_table
        .as_table()
        .map(|t| t.keys().cloned().collect::<HashSet<String>>())
        .unwrap_or_default();
    let current_keys = current_table
        .as_table()
        .map(|t| t.keys().cloned().collect::<HashSet<String>>())
        .unwrap_or_default();

    println!("Last keys: {:?}", last_keys);
    println!("Current keys: {:?}", current_keys);

    let added: Vec<String> = current_keys
        .iter()
        .filter(|k| !last_keys.contains(*k))
        .cloned()
        .collect();
    let removed: Vec<String> = last_keys
        .iter()
        .filter(|k| !current_keys.contains(*k))
        .cloned()
        .collect();
    let common = last_keys
        .intersection(&current_keys)
        .cloned()
        .collect::<HashSet<String>>();

    println!("Added: {:?}", added);
    println!("Removed: {:?}", removed);
    println!("Common: {:?}", common);

    for key in &common {
        println!("Checking key: {}", key);
    }
}
