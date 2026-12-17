import { useRef } from "react";
import { fullyPlayed } from "../../lib/performance/referenceReview";

export default function ReviewedReferencePlayer({url, label, onProgress}: {
  url:string; label:string; onProgress(complete:boolean):void;
}) {
  const fromStart = useRef(false);
  return <audio controls preload="none" aria-label={label} src={url}
    onPlay={e => {
      if (e.currentTarget.currentTime <= 0.02) {
        fromStart.current = true;
        onProgress(false);
      }
    }}
    onSeeking={() => {fromStart.current = false;onProgress(false);}}
    onSeeked={e => {
      if (!e.currentTarget.paused && e.currentTarget.currentTime <= 0.02) fromStart.current = true;
    }}
    onEnded={e => {
      const completed = fromStart.current && fullyPlayed(e.currentTarget);
      fromStart.current = false;
      onProgress(completed);
    }} />;
}
