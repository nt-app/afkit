// Errors of IPC commands. The backend rejects with `{ kind, message }`; the wrappers in commands.ts turn
// every rejection into an `IpcError`, so UI code can switch on `kind` and show its own translation.

export type ClickerErrorKind =
  | 'invalidConfig'
  | 'pointOffScreen'
  | 'hook'
  | 'captureBusy'
  | 'screen'
  | 'invalidArgument'
  | 'engineUnavailable';

export type PowerErrorKind =
  | 'cancelled'
  | 'notSupported'
  | 'handoffUnsupported'
  | 'privilegeNotHeld'
  | 'shutdownInProgress'
  | 'invalidArgument'
  | 'spawn'
  | 'os';

export type ProcessErrorKind =
  | 'os'
  | 'invalidArgument'
  | 'noIcon'
  | 'encode'
  | 'noForegroundWindow'
  | 'protected';

export type SchedulerErrorKind = 'notFound' | 'notActive' | 'invalidDuration' | 'invalidTime';

/** Errors of the app itself; `ipc` is a transport failure (no backend error object). */
export type AppErrorKind = 'invalidInput' | 'internal' | 'ipc';

export type IpcErrorKind = ClickerErrorKind | PowerErrorKind | ProcessErrorKind | SchedulerErrorKind | AppErrorKind;

const KNOWN_KINDS: ReadonlySet<string> = new Set<IpcErrorKind>([
  'invalidConfig',
  'pointOffScreen',
  'hook',
  'captureBusy',
  'screen',
  'invalidArgument',
  'engineUnavailable',
  'cancelled',
  'notSupported',
  'handoffUnsupported',
  'privilegeNotHeld',
  'shutdownInProgress',
  'spawn',
  'os',
  'noIcon',
  'encode',
  'noForegroundWindow',
  'protected',
  'notFound',
  'notActive',
  'invalidDuration',
  'invalidTime',
  'invalidInput',
  'internal',
  'ipc',
]);

function isKnownKind(kind: string): kind is IpcErrorKind {
  return KNOWN_KINDS.has(kind);
}

/** A failed command. `message` is English text from the backend, for logs and details. */
export class IpcError extends Error {
  readonly kind: IpcErrorKind;

  constructor(kind: IpcErrorKind, message: string) {
    super(message);
    this.name = 'IpcError';
    this.kind = kind;
  }
}

/** Normalises whatever `invoke` rejected with. */
export function toIpcError(raw: unknown): IpcError {
  if (raw instanceof IpcError) {
    return raw;
  }
  if (typeof raw === 'object' && raw !== null && 'kind' in raw && 'message' in raw) {
    const { kind, message } = raw;
    if (typeof kind === 'string' && typeof message === 'string') {
      return new IpcError(isKnownKind(kind) ? kind : 'internal', message);
    }
  }
  if (raw instanceof Error) {
    return new IpcError('ipc', raw.message);
  }
  return new IpcError('ipc', typeof raw === 'string' ? raw : String(raw));
}

export function isIpcError(value: unknown, kind?: IpcErrorKind): value is IpcError {
  return value instanceof IpcError && (kind === undefined || value.kind === kind);
}
