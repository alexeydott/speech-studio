import Hint from "../Hint";
import type { ActingHelpTopic, useActingHelp } from "../../lib/performance/actingHelp";

export function ActingHelpNotes({ help, visible }: {
  help: ReturnType<typeof useActingHelp>; visible?: ActingHelpTopic;
}) {
  return <div className="text-xs text-[var(--color-muted)]">
    {help.notes.map(note => <p key={note.topic} id={note.id} className={note.topic === visible || note.topic === help.active ? undefined : "sr-only"}>
      {note.text}
    </p>)}
    {visible && <Hint text={help.notes.find(note => note.topic === visible)?.text ?? ""} />}
  </div>;
}
