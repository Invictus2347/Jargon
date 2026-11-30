import { useEffect, useState } from "react";

/** Start static until actual browser preferences and visibility are available. */
export function useMotionPolicy(visible: boolean, editing = false) {
  const [policy, setPolicy] = useState({
    reduced: true,
    opaque: true,
    hidden: true,
  });
  useEffect(() => {
    if (!visible) {
      setPolicy({ reduced: true, opaque: true, hidden: true });
      return;
    }
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    const transparency = window.matchMedia(
      "(prefers-reduced-transparency: reduce)",
    );
    const contrast = window.matchMedia("(forced-colors: active)");
    const increasedContrast = window.matchMedia("(prefers-contrast: more)");
    const update = () =>
      setPolicy({
        reduced:
          motion.matches || contrast.matches || increasedContrast.matches,
        opaque:
          transparency.matches || contrast.matches || increasedContrast.matches,
        hidden: document.visibilityState !== "visible",
      });
    update();
    for (const query of [motion, transparency, contrast, increasedContrast])
      query.addEventListener("change", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      for (const query of [motion, transparency, contrast, increasedContrast])
        query.removeEventListener("change", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, [visible]);
  return {
    ...policy,
    animate: visible && !editing && !policy.hidden && !policy.reduced,
  };
}
