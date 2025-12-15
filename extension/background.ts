declare const browser: any;

import type { PageInfo } from "../bindings/PageInfo";
import type { ArchiveRequest } from "../bindings/ArchiveRequest"

async function archivePage(metadata: PageInfo): Promise<void> {
  const tabs = await browser.tabs.query({ active: true, currentWindow: true });

  if (!tabs.length || tabs[0].id === undefined) {
    return;
  }

  const tabId = tabs[0].id;

  const response = await browser.tabs.sendMessage(tabId, { type: "getHtml" });

  const payload: ArchiveRequest = {
    metadata: metadata,
    html: response.html,
  };

  // TODO: export the url in rust stuff?
  await fetch("http://localhost:3000/save", {
    method: "POST",
    headers: {
      "Content-Type": "application/json; charset=utf-8"
    },
    body: JSON.stringify(payload)
  });
}

browser.runtime.onMessage.addListener((message: any) => {
  if (message.type === "archivePage" && message.payload) {
    const metadata: PageInfo = message.payload;
    archivePage(metadata)
  }
});
