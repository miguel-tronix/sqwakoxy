---
name: rust-cli-separation-of-concerns
description: 'Refactor Rust CLI binary projects to separate concerns across main.rs and lib.rs with structured error handling.'
---

# Rust CLI Separation of Concerns

Refactor binary projects when `main` gains too many responsibilities (argument parsing, configuration, file I/O, core domain logic).

## Guidelines for `main.rs` vs `lib.rs`

Split the binary project into `main.rs` and `lib.rs`:

- **Move core logic to `lib.rs`**: keeps domain logic unit-testable outside binary execution.
- **Keep `main.rs` minimal**: limit responsibilities strictly to:
  1. Parsing command line arguments (e.g. calling `Config::build(&args)`).
  2. Setting up additional configuration.
  3. Calling entrypoint logic (`run(config)` in `lib.rs`).
  4. Handling returned errors and exiting with a status code.

## Implementation Steps

### 1. Group Arguments into a Configuration Struct

Avoid returning loose tuples or passing raw argument slices throughout the application. Group related configuration values into a dedicated `Config` struct:

```rust
pub struct Config {
    pub query: String,
    pub file_path: String,
}
```

### 2. Parse and Validate via Fallible Constructor (`build`)

Replace panics or `new` functions that can fail with a `build` constructor returning `Result`:

```rust
impl Config {
    pub fn build(args: &[String]) -> Result<Config, &'static str> {
        if args.len() < 3 {
            return Err("not enough arguments");
        }

        let query = args[1].clone();
        let file_path = args[2].clone();

        Ok(Config { query, file_path })
    }
}
```

Handle parsing failures in `main` cleanly with `unwrap_or_else`:

```rust
let config = Config::build(&args).unwrap_or_else(|err| {
    eprintln!("Problem parsing arguments: {err}");
    std::process::exit(1);
});
```

### 3. Extract Core Execution to `run` Returning `Result<(), Box<dyn Error>>`

Propagate errors from file operations or logic using the `?` operator instead of calling `expect` or `panic!`:

```rust
use std::error::Error;
use std::fs;

pub fn run(config: Config) -> Result<(), Box<dyn Error>> {
    let contents = fs::read_to_string(config.file_path)?;

    for line in search(&config.query, &contents) {
        println!("{line}");
    }

    Ok(())
}
```

### 4. Handle Execution Errors in `main` with `if let Err`

Because `run` returns `()` on success, use `if let` instead of `unwrap_or_else`:

```rust
if let Err(e) = minigrep::run(config) {
    eprintln!("Application error: {e}");
    std::process::exit(1);
}
```
