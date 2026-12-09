//! Ports of `test/detectFrameworks.test.ts`, `findEntryPoints.test.ts`, `detectPythonPort.test.ts`
//! and `probePythonVersion.test.ts`, plus the edge cases of the scanners.

use super::entry::*;
use super::frameworks::*;
use super::interpreters::parse_python_version;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

// ---- detectFrameworks.test.ts ----

#[test]
fn pep621_extracts_the_dependencies_array() {
    let toml = "\n[project]\nname = \"x\"\ndependencies = [\n  \"django>=4.2\",\n  \"requests\",\n  \"fastapi>=0.100\",\n]\n";
    assert_eq!(parse_pyproject_dependencies(toml), s(&["django", "requests", "fastapi"]));
}

#[test]
fn pep621_without_a_project_section_is_empty() {
    assert!(parse_pyproject_dependencies("# empty").is_empty());
}

#[test]
fn pep621_strips_versions_and_extras() {
    let toml = "[project]\ndependencies = [\"uvicorn[standard]>=0.27\", \"celery[redis]==5.3.0\"]";
    assert_eq!(parse_pyproject_dependencies(toml), s(&["uvicorn", "celery"]));
}

#[test]
fn poetry_keys_without_python() {
    let toml = "\n[tool.poetry.dependencies]\npython = \"^3.11\"\nflask = \"^3.0\"\ngunicorn = \"21.2.0\"\n";
    assert_eq!(parse_poetry_dependencies(toml), s(&["flask", "gunicorn"]));
}

#[test]
fn requirements_strip_pins_extras_comments_and_options() {
    let text = "\ndjango>=4.2.0  # web framework\nfastapi[standard]==0.105.0\ncelery\n# comment line\n-r other.txt\n";
    assert_eq!(parse_requirements_txt(text), s(&["django", "fastapi", "celery"]));
}

#[test]
fn requirements_handle_hash_continuations() {
    assert_eq!(parse_requirements_txt("numpy==1.26.0 \\\n  --hash=sha256:abc"), s(&["numpy"]));
}

#[test]
fn requirements_with_crlf_line_endings() {
    assert_eq!(parse_requirements_txt("flask==3.0 # web\r\nrequests\r\n"), s(&["flask", "requests"]));
}

#[test]
fn setup_cfg_install_requires() {
    let cfg = "[metadata]\nname = x\n\n[options]\npython_requires = >=3.9\ninstall_requires =\n    django>=4\n    celery[redis]\npackages = find:\n";
    assert_eq!(parse_setup_cfg_install_requires(cfg), s(&["django", "celery"]));
    assert!(parse_setup_cfg_install_requires("[metadata]\nname = x\n").is_empty());
    // Pins with `==` are items, not options.
    assert_eq!(parse_setup_cfg_install_requires("[options]\ninstall_requires =\n    flask==3.0\n    gunicorn\n"), s(&["flask", "gunicorn"]));
}

#[test]
fn known_frameworks_map_package_names() {
    assert_eq!(known_frameworks_from_packages(&s(&["django", "requests"])), ["django"]);
    assert_eq!(known_frameworks_from_packages(&s(&["fastapi", "uvicorn"])), ["fastapi", "uvicorn"]);
    assert!(known_frameworks_from_packages(&s(&["numpy", "pytz"])).is_empty());
    assert_eq!(known_frameworks_from_packages(&s(&["Flask", "django", "django"])), ["flask", "django"]);
}

#[test]
fn imports_match_from_and_import_forms() {
    assert_eq!(parse_import_statements("import os\nfrom flask import Flask\napp = Flask(__name__)\n"), ["flask"]);
    assert_eq!(parse_import_statements("import django\nimport celery.schedules\n"), ["django", "celery"]);
}

#[test]
fn indented_imports_match_too() {
    assert_eq!(parse_import_statements("try:\n    import fastapi\nexcept ImportError:\n    pass\n"), ["fastapi"]);
}

#[test]
fn no_known_imports() {
    assert!(parse_import_statements("import os\nimport sys\n").is_empty());
    assert!(parse_import_statements("").is_empty());
}

#[test]
fn imports_are_deduplicated() {
    assert_eq!(parse_import_statements("import flask\nfrom flask import Blueprint\n"), ["flask"]);
}

// ---- findEntryPoints.test.ts ----

#[test]
fn main_guard_lines() {
    assert!(is_main_guard_line("if __name__ == \"__main__\":"));
    assert!(is_main_guard_line("if __name__ == '__main__':"));
    assert!(is_main_guard_line("    if __name__ == \"__main__\":"));
    assert!(!is_main_guard_line("print(\"__main__\")"));
    assert!(!is_main_guard_line("# if __name__ == \"__main__\":"));
    assert!(!is_main_guard_line(""));
}

#[test]
fn dotted_names_from_paths() {
    assert_eq!(split_dotted_from_path("src/mypkg/cli.py", "src"), "mypkg.cli");
    assert_eq!(split_dotted_from_path("mypkg/sub/cli.py", ""), "mypkg.sub.cli");
    assert_eq!(split_dotted_from_path("mypkg/__main__.py", ""), "mypkg");
    assert_eq!(split_dotted_from_path("src/mypkg/__main__.py", "src"), "mypkg");
    assert_eq!(split_dotted_from_path("notes.txt", ""), "");
}

// ---- detectPythonPort.test.ts ----

#[test]
fn procfile_ports() {
    assert_eq!(parse_procfile_port("web: uvicorn app:main --port 9000"), Some(9000));
    assert_eq!(parse_procfile_port("web: flask run -p 7000"), Some(7000));
    assert_eq!(parse_procfile_port("web: gunicorn app:app -b 0.0.0.0:8500"), Some(8500));
    assert_eq!(parse_procfile_port("web: celery worker"), None);
    assert_eq!(parse_procfile_port(""), None);
}

#[test]
fn framework_default_ports() {
    assert_eq!(default_port("django"), Some(8000));
    assert_eq!(default_port("flask"), Some(5000));
    assert_eq!(default_port("celery"), None);
    assert_eq!(default_port(""), None);
}

// ---- probePythonVersion.test.ts ----

#[test]
fn python_version_text() {
    assert_eq!(parse_python_version("Python 3.12.1\n").as_deref(), Some("3.12.1"));
    assert_eq!(parse_python_version("  Python 3.11.7  ").as_deref(), Some("3.11.7"));
    assert_eq!(parse_python_version(""), None);
    assert_eq!(parse_python_version("hello world"), None);
    assert_eq!(parse_python_version("Python 3.13.0a3").as_deref(), Some("3.13.0a3"));
}

// ---- frameworkCommands.ts ----

#[test]
fn framework_command_table() {
    assert_eq!(commands("django")[..2], ["runserver", "runserver 0.0.0.0:8000"]);
    assert_eq!(commands("fastapi"), ["app:main --reload"]);
    assert_eq!(commands("flask"), ["--app app run", "--app app run --debug"]);
    assert_eq!(commands("gunicorn"), ["app:app -b 0.0.0.0:8000", "app:app -w 4 -b 0.0.0.0:8000"]);
    assert!(commands("typer").is_empty());
    assert!(commands("").is_empty());
}
