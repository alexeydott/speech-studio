import type { SetupComponent } from "./api";

// GPU memory gates a fresh model, but not maintenance of an existing
// optional engine on a system where the model may not fit anymore.
export const componentDownloadNeedsMoreVram = (
  component: Pick<SetupComponent, "fitsVram" | "installed" | "engineUpdateAvailable">,
): boolean => component.fitsVram === false && !component.installed && !component.engineUpdateAvailable;
