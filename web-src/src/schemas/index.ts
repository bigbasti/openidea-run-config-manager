// The page builds the form from the adapter's detection context: Rust sends `kind` and
// `context`, never a schema. One module per configuration type (`schemas/<kind>.ts`, the TS
// adapter's `getFormSchema`), registered here as the adapter tasks port them.
import type { RunConfigType } from '../shared/types';
import type { FormSchema } from '../shared/formSchema';
import { customCommandSchema } from './custom-command';
import { dockerSchema } from './docker';
import { gradleTaskSchema } from './gradle-task';
import { goSchema } from './go';
import { httpRequestSchema } from './http-request';
import { javaSchema } from './java';
import { mavenGoalSchema } from './maven-goal';
import { npmSchema } from './npm';
import { pythonSchema } from './python';
import { quarkusSchema } from './quarkus';
import { springBootSchema } from './spring-boot';
import { tomcatSchema } from './tomcat';

export type SchemaFn = (context: Record<string, unknown>) => FormSchema;

const SCHEMAS: Partial<Record<RunConfigType, SchemaFn>> = {
  'custom-command': customCommandSchema,
  docker: dockerSchema,
  go: goSchema,
  'http-request': httpRequestSchema,
  'gradle-task': gradleTaskSchema,
  java: javaSchema,
  'maven-goal': mavenGoalSchema,
  npm: npmSchema,
  python: pythonSchema,
  quarkus: quarkusSchema,
  'spring-boot': springBootSchema,
  tomcat: tomcatSchema,
};

/** The form of `kind` for a detection `context`; throws for a type without a form yet. */
export function schemaFor(kind: RunConfigType, context: Record<string, unknown>): FormSchema {
  const fn = SCHEMAS[kind];
  if (!fn) throw new Error(`No form for configuration type "${kind}" yet.`);
  return fn(context);
}

/** Registers (or, in tests, replaces) the form of `kind`. */
export function registerSchema(kind: RunConfigType, fn: SchemaFn): void {
  SCHEMAS[kind] = fn;
}
