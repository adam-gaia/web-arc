declare const browser: any;

import type { PageInfo } from "../bindings/PageInfo";
import type { Project } from "../bindings/Project";

const SERVER_URL = "http://localhost:3000";

function parseTags(raw: string): string[] {
  return raw.split(",").map((t) => t.trim()).filter((t) => t.length > 0);
}

function isArchiveUrl(url: string): boolean {
  return url.includes("localhost:3000") ||
         url.includes("127.0.0.1:3000") ||
         url.includes("/archive/");
}

async function fetchTags(): Promise<string[]> {
  try {
    const response = await fetch(`${SERVER_URL}/tags`);
    if (!response.ok) throw new Error("Failed to fetch tags");
    return await response.json();
  } catch {
    return [];
  }
}

async function fetchProjects(): Promise<Project[]> {
  try {
    const response = await fetch(`${SERVER_URL}/projects`);
    if (!response.ok) throw new Error("Failed to fetch projects");
    return await response.json();
  } catch {
    return [];
  }
}

async function checkServerHealth(): Promise<boolean> {
  try {
    const response = await fetch(`${SERVER_URL}/tags`);
    return response.ok;
  } catch {
    return false;
  }
}

interface CheckUrlResponse {
  archived: boolean;
  archive_id?: string;
  title?: string;
  tags?: string[];
  notes?: string;
  project_ids?: number[];
}

async function checkIfArchived(url: string): Promise<CheckUrlResponse | null> {
  try {
    const response = await fetch(`${SERVER_URL}/api/check-url?url=${encodeURIComponent(url)}`);
    if (!response.ok) return null;
    return await response.json();
  } catch {
    return null;
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  const titleInput = document.getElementById("title-input") as HTMLInputElement | null;
  const urlDisplay = document.getElementById("url-display") as HTMLDivElement | null;
  const tagsInput = document.getElementById("tags-input") as HTMLInputElement | null;
  const tagsAutocomplete = document.getElementById("tags-autocomplete") as HTMLDivElement | null;
  const projectSelect = document.getElementById("project-select") as HTMLSelectElement | null;
  const notesInput = document.getElementById("notes-input") as HTMLInputElement | null;
  const archiveButton = document.getElementById("archive-button") as HTMLButtonElement | null;
  const autoTimerContainer = document.getElementById("auto-timer-container") as HTMLDivElement | null;
  const autoTimerBar = document.getElementById("auto-timer-bar") as HTMLDivElement | null;
  const warningMessage = document.getElementById("warning-message") as HTMLDivElement | null;
  const errorMessage = document.getElementById("error-message") as HTMLDivElement | null;

  if (!titleInput || !urlDisplay || !tagsInput || !archiveButton || !notesInput || !projectSelect) {
    return;
  }

  const tabs = await browser.tabs.query({ active: true, currentWindow: true });
  const tab = tabs[0];

  const initialTitle: string = tab?.title ?? "";
  const initialUrl: string = tab?.url ?? "";

  titleInput.value = initialTitle;
  urlDisplay.textContent = initialUrl;

  // Check if server is running
  const serverHealthy = await checkServerHealth();
  if (!serverHealthy) {
    if (errorMessage) {
      errorMessage.textContent = "Server is not running. Start the web-archive server to save pages.";
      errorMessage.style.display = "block";
    }
    archiveButton.disabled = true;
    if (autoTimerContainer) {
      autoTimerContainer.style.display = "none";
    }
    return;
  }

  // Check if this is an archive URL
  if (isArchiveUrl(initialUrl)) {
    if (warningMessage) {
      warningMessage.textContent = "This page is already archived. Cannot archive an archived page.";
      warningMessage.style.display = "block";
    }
    archiveButton.disabled = true;
    if (autoTimerContainer) {
      autoTimerContainer.style.display = "none";
    }
    return;
  }

  // Check if page is already archived (for re-import mode)
  let isReimportMode = false;
  const existingArchive = await checkIfArchived(initialUrl);

  if (existingArchive?.archived) {
    isReimportMode = true;

    // Pre-fill form with existing metadata
    if (existingArchive.title) titleInput.value = existingArchive.title;
    if (existingArchive.tags) tagsInput.value = existingArchive.tags.join(", ");
    if (existingArchive.notes) notesInput.value = existingArchive.notes;
    if (existingArchive.project_ids?.length) {
      projectSelect.value = existingArchive.project_ids[0].toString();
    }

    // Change button text and style
    archiveButton.textContent = "Re-import this page";
    archiveButton.classList.add("reimport-mode");

    // Update auto-submit label
    const timerLabel = document.getElementById("auto-timer-label");
    if (timerLabel) timerLabel.textContent = "Auto re-import in 3 seconds...";
  }

  // Fetch and populate tags for autocomplete
  let allTags: string[] = [];
  fetchTags().then(tags => {
    allTags = tags;
  });

  // Fetch and populate projects
  fetchProjects().then(projects => {
    projects.forEach(project => {
      const option = document.createElement("option");
      option.value = project.id.toString();
      option.textContent = project.name;
      projectSelect.appendChild(option);
    });

    // Re-select project if in reimport mode (projects load async)
    if (isReimportMode && existingArchive?.project_ids?.length) {
      projectSelect.value = existingArchive.project_ids[0].toString();
    }
  });

  // Tag autocomplete functionality
  if (tagsInput && tagsAutocomplete) {
    tagsInput.addEventListener("input", () => {
      const value = tagsInput.value;
      const parts = value.split(",");
      const currentTag = parts[parts.length - 1].trim().toLowerCase();

      if (currentTag.length === 0) {
        tagsAutocomplete.style.display = "none";
        return;
      }

      const matches = allTags.filter(tag =>
        tag.toLowerCase().includes(currentTag) &&
        !parts.slice(0, -1).map(p => p.trim().toLowerCase()).includes(tag.toLowerCase())
      ).slice(0, 5);

      if (matches.length === 0) {
        tagsAutocomplete.style.display = "none";
        return;
      }

      tagsAutocomplete.innerHTML = "";
      matches.forEach(tag => {
        const item = document.createElement("div");
        item.className = "autocomplete-item";
        item.textContent = tag;
        item.addEventListener("click", () => {
          const parts = tagsInput.value.split(",");
          parts[parts.length - 1] = tag;
          tagsInput.value = parts.join(", ") + ", ";
          tagsAutocomplete.style.display = "none";
          tagsInput.focus();
        });
        tagsAutocomplete.appendChild(item);
      });
      tagsAutocomplete.style.display = "block";
    });

    // Hide autocomplete when clicking outside
    document.addEventListener("click", (e) => {
      if (e.target !== tagsInput && e.target !== tagsAutocomplete) {
        tagsAutocomplete.style.display = "none";
      }
    });
  }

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

  const showSuccessState = (isReimport: boolean): void => {
    const successMessage = document.getElementById("success-message");
    const successText = document.getElementById("success-text");

    if (!successMessage) return;

    // Hide all form elements
    document.querySelectorAll("body > *:not(#success-message)").forEach((el) => {
      (el as HTMLElement).style.display = "none";
    });

    // Show success message
    successMessage.style.display = "flex";

    if (isReimport) {
      successMessage.classList.add("reimport");
      if (successText) successText.textContent = "Page re-imported!";
    } else {
      if (successText) successText.textContent = "Page archived!";
    }
  };

  const submit = async (): Promise<void> => {
    const title = titleInput.value.trim() || initialTitle;
    const url = initialUrl;
    const tags = parseTags(tagsInput.value);
    const notes = notesInput.value.trim() || null;
    const projectId = projectSelect.value ? BigInt(projectSelect.value) : null;

    const payload: PageInfo = {
      title,
      url,
      tags,
      notes,
      project_id: projectId,
      reimport: isReimportMode
    };

    // Disable button to prevent double-submit
    archiveButton.disabled = true;
    archiveButton.textContent = isReimportMode ? "Re-importing..." : "Archiving...";

    try {
      await browser.runtime.sendMessage({
        type: "archivePage",
        payload
      });

      // Show success state
      showSuccessState(isReimportMode);

      // Close after a brief delay so user sees the success
      setTimeout(() => {
        window.close();
      }, 800);
    } catch (err) {
      archiveButton.disabled = false;
      archiveButton.textContent = isReimportMode ? "Re-import this page" : "Archive this page";
      if (errorMessage) {
        errorMessage.textContent = "Failed to save page. Please try again.";
        errorMessage.style.display = "block";
      }
    }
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
  const interactiveElements: HTMLElement[] = [titleInput, tagsInput, notesInput, projectSelect, archiveButton];

  interactiveElements.forEach((el) => {
    el.addEventListener("input", markUserInteraction);
    el.addEventListener("keydown", markUserInteraction);
    el.addEventListener("mousedown", markUserInteraction);
    el.addEventListener("change", markUserInteraction);
  });

  archiveButton.addEventListener("click", async () => {
    await submit();
  });
});
