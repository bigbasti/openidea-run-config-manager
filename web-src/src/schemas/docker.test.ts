// Form tests of the Docker type: the cases of `DockerAdapter.test.ts` (getFormSchema) plus field order.
import { describe, expect, test } from 'vitest';
import { dockerSchema, type ContainerInfo, type ContainerSummary } from './docker';
import { schemaFor } from './index';

const summary = (over: Partial<ContainerSummary> = {}): ContainerSummary => ({
  id: 'abc123def456789012345678901234567890',
  name: 'test-container',
  image: 'nginx:latest',
  state: 'running',
  status: 'Up 1 hour',
  ports: '0.0.0.0:8080->80/tcp',
  ...over,
});

const containerField = (ctx: Record<string, unknown>) =>
  dockerSchema(ctx).typeSpecific.find(f => f.key === 'typeOptions.containerId') as any;
const infoField = (ctx: Record<string, unknown>) =>
  dockerSchema(ctx).typeSpecific.find(f => f.key === 'typeOptions.containerInfo') as any;

describe('docker form schema', () => {
  test('is registered for the docker type', () => {
    expect(schemaFor('docker', {})).toEqual(dockerSchema({}));
  });

  test('fields in the order of the extension', () => {
    const s = dockerSchema({});
    expect(s.common.map(f => f.key)).toEqual(['name']);
    expect(s.typeSpecific.map(f => f.key)).toEqual(['typeOptions.containerId', 'typeOptions.containerInfo']);
    expect(s.advanced.map(f => f.key)).toEqual(['dependsOn']);
  });

  test('running container appears in the "Running" group', () => {
    const f = containerField({ containers: [summary({ id: 'r1', name: 'running-one' })] });
    expect(f.kind).toBe('selectOrCustom');
    expect(f.options).toHaveLength(1);
    expect(f.options[0].group).toBe('Running');
    expect(f.options[0].value).toBe('r1');
  });

  test('stopped containers go into "Stopped / other", running first', () => {
    const f = containerField({
      containers: [
        summary({ id: 's1', name: 'stopped', state: 'exited', status: 'Exited (0) 1 minute ago' }),
        summary({ id: 'r1', name: 'running' }),
      ],
    });
    expect(f.options[0]).toMatchObject({ value: 'r1', group: 'Running' });
    expect(f.options[1]).toMatchObject({ value: 's1', group: 'Stopped / other' });
  });

  test('daemon unreachable: warning banner in the info panel and a help text without the sidebar', () => {
    const ctx = { containers: [], dockerAvailable: false, dockerError: 'Cannot connect' };
    const info = infoField(ctx);
    expect(info.kind).toBe('info');
    expect(info.content.banner.kind).toBe('warning');
    expect(info.content.banner.text).toContain('Cannot connect');
    expect(containerField(ctx).help).toContain('Cannot connect');
    expect(containerField(ctx).help).not.toContain('sidebar');
  });

  test('no selection: muted "pick a container" banner', () => {
    expect(infoField({ containers: [summary({ id: 'r1' })] }).content.banner.kind).toBe('muted');
  });

  test('selected container with info renders ports and volumes', () => {
    const info: ContainerInfo = {
      id: 'r1' + '0'.repeat(56),
      name: 'web',
      image: 'nginx:1.25',
      state: 'running',
      created: '2026-01-01T00:00:00Z',
      ports: [{ host: '0.0.0.0:8080', container: '80', protocol: 'tcp' }],
      volumes: [{ source: '/data', destination: '/var/www', mode: 'rw' }],
      env: ['NODE_ENV=production'],
    };
    const f = infoField({
      containers: [summary({ id: 'r1', name: 'web' })],
      selectedContainerId: 'r1',
      selectedContainerInfo: info,
    });
    expect(f.content.banner.kind).toBe('running');
    expect(f.content.lists.find((l: any) => l.label === 'Ports').items).toContain('0.0.0.0:8080 → 80/tcp');
    expect(f.content.lists.find((l: any) => l.label === 'Volumes').items).toContain('/data → /var/www [rw]');
  });
});
