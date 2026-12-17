import { useId, useState } from "react";
import { useTranslation } from "react-i18next";

export const actingHelpTopics = [
  "style","source","storage","recording","trim","scene","cue","batch","resume","losses","pair",
  "first","history","approve","evidence","line","anchors","retain","privateAudio","conversion","jev",
] as const;
export type ActingHelpTopic = typeof actingHelpTopics[number];

export function useActingHelp(...topics: ActingHelpTopic[]) {
  const prefix = useId();
  const [active, setActive] = useState<ActingHelpTopic>();
  const { t } = useTranslation();
  const notes = topics.map(topic => ({ topic, id: prefix + "-" + topic, text: t(`actingHelp.${topic}`) }));
  return {
    notes, active,
    control(topic: ActingHelpTopic) {
      const note = notes.find(note => note.topic === topic);
      return note && { title: note.text, "aria-describedby": note.id, onFocus: () => setActive(topic), onBlur: () => setActive(undefined) };
    },
  };
}
