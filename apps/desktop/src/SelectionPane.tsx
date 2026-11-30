import { ContextPane, type ContextPaneProps } from "./ContextPane";

export function SelectionPane(props: ContextPaneProps) {
  return <ContextPane kind="selection" {...props} />;
}
