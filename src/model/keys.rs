//! Keys the port knows about, transcribed from the zod objects in the VS Code
//! extension's `src/shared/schema.ts` and `src/shared/types.ts`.
//!
//! Saving replaces only these keys; every other key survives (D3).

/// `commonFields` keys of every configuration, plus `type` and `typeOptions`.
pub const BASE_KEYS: &[&str] = &[
    "id",
    "name",
    "projectPath",
    "workspaceFolder",
    "env",
    "envFiles",
    "closeTerminalOnExit",
    "programArgs",
    "vmArgs",
    "port",
    "dependsOn",
    "group",
    "type",
    "typeOptions",
];

const NPM: &[&str] = &["scriptName", "packageManager", "nodePath"];

const SPRING_BOOT: &[&str] = &[
    "launchMode", "buildTool", "gradleCommand", "profiles", "mainClass", "classpath", "jdkPath", "module",
    "gradlePath", "mavenPath", "buildRoot", "debugPort", "rebuildOnSave", "colorOutput", "recomputeClasspathOnRun",
];

const TOMCAT: &[&str] = &[
    "tomcatHome", "jdkPath", "httpPort", "httpsPort", "ajpPort", "jmxPort", "debugPort", "buildProjectPath",
    "buildRoot", "buildTool", "gradleCommand", "gradlePath", "mavenPath", "artifactPath", "artifactKind",
    "applicationContext", "profiles", "vmOptions", "reloadable", "rebuildOnSave", "colorOutput",
];

const QUARKUS: &[&str] = &[
    "launchMode", "buildTool", "gradleCommand", "profile", "jdkPath", "module", "gradlePath", "mavenPath",
    "buildRoot", "debugPort", "colorOutput",
];

const JAVA: &[&str] = &[
    "launchMode", "buildTool", "gradleCommand", "mainClass", "classpath", "customArgs", "jdkPath", "module",
    "gradlePath", "mavenPath", "buildRoot", "debugPort", "colorOutput",
];

const PYTHON: &[&str] = &[
    "launchMode", "pythonPath", "scriptPath", "moduleName", "framework", "frameworkCommand", "pytestArgs",
    "customArgs", "buildRoot",
];

const MAVEN_GOAL: &[&str] = &["goal", "jdkPath", "mavenPath", "buildRoot", "colorOutput"];

const GRADLE_TASK: &[&str] = &["task", "gradleCommand", "jdkPath", "gradlePath", "buildRoot", "colorOutput"];

const CUSTOM_COMMAND: &[&str] = &["command", "cwd", "shell", "interactive", "colorOutput"];

const DOCKER: &[&str] = &["containerId", "containerName"];

const HTTP_REQUEST: &[&str] = &[
    "url", "method", "customMethod", "queryParams", "headers", "bodyKind", "bodyRaw", "bodyForm", "authKind",
    "authBasic", "authBearer", "authApiKey", "authOAuthClientCredentials", "timeoutMs", "followRedirects",
    "verifyTls", "assertScript", "responseSink",
];

const GO: &[&str] = &[
    "launchMode", "goPath", "packagePath", "testArgs", "outputPath", "customArgs", "buildRoot", "race", "colorOutput",
];

/// The `typeOptions` keys the port owns for a configuration type (empty for unknown types).
pub fn type_option_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "npm" => NPM,
        "spring-boot" => SPRING_BOOT,
        "tomcat" => TOMCAT,
        "quarkus" => QUARKUS,
        "java" => JAVA,
        "python" => PYTHON,
        "maven-goal" => MAVEN_GOAL,
        "gradle-task" => GRADLE_TASK,
        "custom-command" => CUSTOM_COMMAND,
        "docker" => DOCKER,
        "http-request" => HTTP_REQUEST,
        "go" => GO,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::KNOWN_TYPES;

    #[test]
    fn every_known_type_has_keys() {
        for kind in KNOWN_TYPES {
            assert!(!type_option_keys(kind).is_empty(), "{kind}");
        }
        assert!(type_option_keys("nope").is_empty());
    }

    #[test]
    fn spot_checks() {
        assert!(type_option_keys("spring-boot").contains(&"recomputeClasspathOnRun"));
        assert!(type_option_keys("tomcat").contains(&"jmxPort"));
        assert!(type_option_keys("http-request").contains(&"authOAuthClientCredentials"));
        assert!(BASE_KEYS.contains(&"closeTerminalOnExit"));
        assert_eq!(BASE_KEYS.len(), 14);
    }
}
