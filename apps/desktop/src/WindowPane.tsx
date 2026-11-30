import { ContextPane, type ContextPaneProps } from "./ContextPane";

export function WindowPane(props: ContextPaneProps) {
  return <ContextPane kind="window" {...props} />;
}
