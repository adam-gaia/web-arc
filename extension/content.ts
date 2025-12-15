declare const browser: any;

browser.runtime.onMessage.addListener(
  (message: any, _sender: any, sendResponse: (response: any) => void) => {
    if (message.type === "getHtml") {
      const html = document.documentElement.outerHTML;
      sendResponse({ html });
    }
  }
);
