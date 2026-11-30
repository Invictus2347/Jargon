import { useEffect, useState } from "react";
import { profileCommand } from "./ipc";
import type { ProfileReply } from "./generated/contracts";

/**
 * Native profile snapshot plus the profile resolved for the current topic.
 * Writing profiles can push newer replies through the returned setter.
 */
export function useProfileReply(privacyEpoch: number, topic: string | null) {
  const [reply, setReply] = useState<ProfileReply | null>(null);
  useEffect(() => {
    let disposed = false;
    void profileCommand({ kind: "get" })
      .then((value) => {
        if (!disposed) setReply(value);
      })
      .catch(() => {
        if (!disposed) setReply(null);
      });
    return () => {
      disposed = true;
    };
  }, [privacyEpoch, topic]);
  return [reply, setReply] as const;
}
