/** Opens the header's actions: a phone's ⋯ sheet (`.topbar-more`, the sidebar as a sheet
 * with its actions first), else, wider (a tablet, a foldable's panes), the header's ⋯ menu
 * (`.conversation-menu`). Returns the action named `name` in whichever opened. */
export async function headerAction(page, name) {
  const more = page.locator(".topbar .topbar-more");
  if (await more.isVisible()) {
    await more.click();
    return page
      .locator("#twr-sidebar .sidebar-actions")
      .getByRole("button", { name, exact: true });
  }
  await page.locator(".topbar .conversation-menu > summary").click();
  return page
    .locator(".topbar .conversation-menu")
    .getByRole("button", { name, exact: true });
}

/** Closes the header's actions if open: the ⋯ sheet's Hide sidebar, or the ⋯ menu. */
export async function closeHeaderActions(page) {
  const sheet = page.locator("#twr-sidebar[role=dialog]");
  if (await sheet.isVisible())
    await sheet
      .getByRole("button", { name: "Hide sidebar", exact: true })
      .click();
  const menu = page.locator(".conversation-menu[open] > summary");
  if (await menu.isVisible()) await menu.click();
}

/** Real click path through the overflow when narrow layouts hide the toolbar action. */
export async function shellAction(page) {
  const control = page
    .locator(".topbar")
    .getByRole("button", { name: "Open shell", exact: true });
  if (await control.isVisible()) return control;
  return headerAction(page, "Open shell");
}
