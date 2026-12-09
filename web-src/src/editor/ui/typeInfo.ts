// The label and brand icon of each configuration type, for the subtitle row of the dialog.
// Labels match the adapters' `label()` in src/adapters/*/mod.rs.
const TYPES: Record<string, { label: string; brand: string }> = {
  'npm': { label: 'npm / Node.js', brand: 'npm' },
  'spring-boot': { label: 'Spring Boot', brand: 'spring-boot' },
  'quarkus': { label: 'Quarkus', brand: 'quarkus' },
  'tomcat': { label: 'Tomcat', brand: 'tomcat' },
  'java': { label: 'Java Application', brand: 'java' },
  'maven-goal': { label: 'Maven Goal', brand: 'maven' },
  'gradle-task': { label: 'Gradle Task', brand: 'gradle' },
  'python': { label: 'Python', brand: '' }, // icons/python.svg is empty
  'go': { label: 'Go', brand: 'go' },
  'docker': { label: 'Docker', brand: 'docker' },
  'http-request': { label: 'HTTP Request', brand: 'http-request' },
  'custom-command': { label: 'Custom Command', brand: 'bash' },
};

export function typeInfo(kind: string | undefined): { label: string; brand: string } {
  return (kind && TYPES[kind]) || { label: kind ?? '', brand: '' };
}
