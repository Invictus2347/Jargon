import { call } from "./ipc";
import type { DirectDataClass, DirectFailure } from "./DirectApiSettings";
import type { OpenRouterSnapshot } from "./OpenRouterSettings";
export interface RouterHostStatus {
  snapshot: OpenRouterSnapshot | null;
  enabled: boolean;
  selected: boolean;
  profileAvailable: boolean;
  error: DirectFailure | null;
  browserConnection: import("./OpenRouterConnectPane").OpenRouterConnectState;
}
export type RouterCommand =
  | {
      kind:
        | "status"
        | "connect_browser"
        | "cancel_browser"
        | "select"
        | "check_route"
        | "restore_key"
        | "revoke_consent"
        | "disconnect"
        | "cancel";
    }
  | { kind: "set_key"; key: string }
  | { kind: "grant_consent"; classes: DirectDataClass[] };
export function routerCommand(
  command: RouterCommand,
): Promise<RouterHostStatus> {
  return call<RouterCommand, RouterHostStatus>("router_ipc", command);
}
