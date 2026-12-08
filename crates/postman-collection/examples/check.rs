//! Reads every JSON file of a folder as rest-manager would: `cargo run -p postman-collection --example check folder`.
//! Prints what each is and how many requests it has, and what could not be read.

fn main() {
    let folder = std::env::args().nth(1).expect("a folder");
    let (mut read, mut requests, mut failed) = (0, 0, 0);
    let mut paths: Vec<_> = std::fs::read_dir(&folder).expect("a folder").flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths.iter().filter(|path| path.extension().is_some_and(|e| e == "json")) {
        let name = path.file_name().unwrap().to_string_lossy();
        match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|text| postman_collection::read(&text).map_err(|e| e.to_string())) {
            Ok(postman_collection::File::Collection(collection)) => {
                read += 1;
                requests += collection.requests().len();
            }
            Ok(postman_collection::File::Environment(environment)) => {
                read += 1;
                println!("environment {name}: {} variables", environment.values.iter().flatten().count());
            }
            Err(error) => {
                failed += 1;
                println!("NOT READ {name}: {error}");
            }
        }
    }
    println!("{read} files read, {requests} requests, {failed} not read");
}
