import { call } from "./ipc";
import type {
  DirectSnapshot,
  DirectFailure,
  DirectDataClass,
} from "./DirectApiSettings";
export interface DirectHostStatus {
  snapshot: DirectSnapshot | null;
  enabled: boolean;
  selected: boolean;
  profileAvailable: boolean;
  error: DirectFailure | null;
}
export type DirectCommand =
  | {
      kind:
        | "status"
        | "select"
        | "restore_key"
        | "disconnect"
        | "revoke_consent"
        | "cancel";
    }
  | { kind: "set_key"; key: string }
  | { kind: "grant_consent"; classes: DirectDataClass[] };
export function directCommand(value: DirectCommand): Promise<DirectHostStatus> {
  return call<DirectCommand, DirectHostStatus>("direct_ipc", value);
}
