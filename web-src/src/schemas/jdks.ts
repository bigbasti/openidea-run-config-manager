// JDK dropdown helpers of the VS Code extension's `src/adapters/spring-boot/probeJdksStreaming.ts`
// (`readJdks`, `jdkOption`) and the `JdkInfo` shape of `detectJdks.ts`, shared by every type with a
// JDK field.

// Detected JDK installation: an absolute directory containing `bin/java`.
export interface JdkInfo {
  path: string;
  version?: string;
  // Distribution name (e.g. "Temurin", "OpenJDK", "Oracle").
  vendor?: string;
}

// Adapter-side helpers: tolerate both shapes during the migration so that
// older saved context (or the initial sync detect()) carrying string[]
// still renders correctly.
export function readJdks(value: unknown): JdkInfo[] {
  if (!Array.isArray(value)) return [];
  return value.map(v => {
    if (typeof v === 'string') return { path: v };
    if (v && typeof v === 'object' && typeof (v as JdkInfo).path === 'string') {
      return v as JdkInfo;
    }
    return null;
  }).filter((v): v is JdkInfo => v !== null);
}

// Format a dropdown option for a JdkInfo. When version is known, label
// reads "/path — Java 21.0.2 (Temurin)"; otherwise just the path.
export function jdkOption(j: JdkInfo): { value: string; label: string } {
  let label = j.path;
  if (j.version) {
    const display = j.vendor ? `Java ${j.version} (${j.vendor})` : `Java ${j.version}`;
    label = `${j.path} — ${display}`;
  }
  return { value: j.path, label };
}
