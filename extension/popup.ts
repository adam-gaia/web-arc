declare const browser: any;

import type { PageInfo } from "../bindings/PageInfo";

function parseTags(raw: string): string[] {
  return raw.split(",").map((t) => t.trim()).filter((t) => t.length > 0);
}

document.addEventListener("DOMContentLoaded", async () => {
  const titleInput = document.getElementById("title-input") as HTMLInputElement | null;
  const urlDisplay = document.getElementById("url-display") as HTMLDivElement | null;
  const tagsInput = document.getElementById("tags-input") as HTMLInputElement | null;
  const notesInput = document.getElementById("notes-input") as HTMLInputElement | null;
  const archiveButton = document.getElementById("archive-button") as HTMLButtonElement | null;
  const autoTimerContainer = document.getElementById("auto-timer-container") as HTMLDivElement | null;
  const autoTimerBar = document.getElementById("auto-timer-bar") as HTMLDivElement | null;


  // TODO: we shouldn't need to fill all fields
  if (!titleInput || !urlDisplay || !tagsInput || !archiveButton || !notesInput) {
    return;
  }

  const tabs = await browser.tabs.query({ active: true, currentWindow: true });
  const tab = tabs[0];

  const initialTitle: string = tab?.title ?? "";
  const initialUrl: string = tab?.url ?? "";

  titleInput.value = initialTitle;
  urlDisplay.textContent = initialUrl;

  const AUTO_SUBMIT_MS = 3000;
  const TIMER_INTERVAL_MS = 50;

  let autoSubmitTimerId: number | null = null;
  let autoTimerIntervalId: number | null = null;
  let userInteracted = false;

  const hideTimerBar = (): void => {
    if (autoTimerContainer) {
      autoTimerContainer.style.display = "none";
    }
  };

  const resetTimerBar = (): void => {
    if (autoTimerBar) {
      autoTimerBar.style.width = "100%";
    }
  };

  const cancelAutoSubmit = (): void => {
    if (autoSubmitTimerId !== null) {
      window.clearTimeout(autoSubmitTimerId);
      autoSubmitTimerId = null;
    }
    if (autoTimerIntervalId !== null) {
      window.clearInterval(autoTimerIntervalId);
      autoTimerIntervalId = null;
    }
    hideTimerBar();
  };

  const markUserInteraction = (): void => {
    userInteracted = true;
    cancelAutoSubmit();
  };

  const submit = async (): Promise<void> => {
    const title = titleInput.value.trim() || initialTitle;
    const url = initialUrl;
    const tags = parseTags(tagsInput.value);
    const notes = tagsInput.value.trim();

    const payload: PageInfo = {
      title,
      url,
      tags,
      notes
    };

    await browser.runtime.sendMessage({
      type: "archivePage",
      payload
    });

    window.close();
  };

  const scheduleAutoSubmit = (): void => {
    resetTimerBar();
    if (autoTimerContainer) {
      autoTimerContainer.style.display = "block";
    }

    const start = performance.now();

    autoSubmitTimerId = window.setTimeout(async () => {
      autoSubmitTimerId = null;
      if (!userInteracted) {
        if (autoTimerIntervalId !== null) {
          window.clearInterval(autoTimerIntervalId);
          autoTimerIntervalId = null;
        }
        await submit();
      }
    }, AUTO_SUBMIT_MS);

    autoTimerIntervalId = window.setInterval(() => {
      const now = performance.now();
      const elapsed = now - start;
      const remaining = Math.max(0, AUTO_SUBMIT_MS - elapsed);
      const fraction = remaining / AUTO_SUBMIT_MS;

      if (autoTimerBar) {
        autoTimerBar.style.width = `${fraction * 100}%`;
      }

      if (remaining <= 0) {
        if (autoTimerIntervalId !== null) {
          window.clearInterval(autoTimerIntervalId);
          autoTimerIntervalId = null;
        }
      }
    }, TIMER_INTERVAL_MS);
  };

  // Start the auto-submit countdown
  scheduleAutoSubmit();

  // Any interaction cancels the auto-submit
  const interactiveElements: HTMLElement[] = [titleInput, tagsInput, notesInput, archiveButton];

  interactiveElements.forEach((el) => {
    // el.addEventListener("focus", markUserInteraction);
    el.addEventListener("input", markUserInteraction);
    el.addEventListener("keydown", markUserInteraction);
    el.addEventListener("mousedown", markUserInteraction);
  });

  archiveButton.addEventListener("click", async () => {
    //markUserInteraction();
    await submit();
  });
});
