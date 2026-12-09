// Popups inside the dialog page: they escape the tables' clipping and take Escape for themselves,
// so the IDE (which closes the dialog on an Escape the page leaves alone) keeps the dialog open.
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { HttpHeadersEditor } from "./HttpHeadersEditor";
import { EnvFilePreviewDialog } from "./EnvFilePreviewDialog";
import { SelectOrCustom } from "./SelectOrCustom";

function escape(target: Element | Window = window): boolean {
  return fireEvent.keyDown(target, { key: "Escape" });
}

describe("header suggestions", () => {
  const rows = [{ key: "Accept", value: "", enabled: true }];

  it("render_outside_the_tables_clipping_container", () => {
    const { container } = render(<HttpHeadersEditor label="Headers" value={rows} onChange={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Pick a common header name" }));
    const list = screen.getByRole("listbox", { name: "Header name suggestions" });
    expect(container.querySelector(".rcm-table")?.contains(list)).toBe(false);
    expect(list.style.position).toBe("fixed");
    fireEvent.mouseDown(screen.getByRole("option", { name: "Content-Type" }));
    expect(screen.getByDisplayValue("Content-Type")).toBeTruthy();
  });

  it("flip_upward_without_room_below", () => {
    render(<HttpHeadersEditor label="Headers" value={rows} onChange={() => {}} />);
    const trigger = screen.getByRole("button", { name: "Pick a common header name" });
    const cell = trigger.closest(".rcm-cell-group") as HTMLElement;
    vi.spyOn(cell, "getBoundingClientRect").mockReturnValue({ top: 700, bottom: 724, left: 10, right: 210, width: 200, height: 24, x: 10, y: 700, toJSON: () => ({}) });
    Object.defineProperty(window, "innerHeight", { value: 768, configurable: true });
    fireEvent.click(trigger);
    const list = screen.getByRole("listbox", { name: "Header name suggestions" });
    expect(list.style.bottom).not.toBe("");
    expect(list.style.top).toBe("");
  });

  it("escape_closes_only_the_suggestions", () => {
    render(<HttpHeadersEditor label="Headers" value={rows} onChange={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Pick a common header name" }));
    expect(escape()).toBe(false);
    expect(screen.queryByRole("listbox")).toBeNull();
  });
});

describe("escape in page popups", () => {
  it("closes_the_env_file_preview_only", () => {
    const onClose = vi.fn();
    render(<EnvFilePreviewDialog filePath=".env" variables={{ A: "1" }} onClose={onClose} />);
    expect(escape()).toBe(false);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes_the_select_option_list_only", () => {
    const options = [{ value: "build", label: "build", group: "Build" }, { value: "test", label: "test", group: "Verify" }];
    render(<SelectOrCustom value="" options={options} ariaLabel="Task" onChange={() => {}} />);
    const trigger = screen.getByRole("combobox", { name: "Task" });
    fireEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(escape(trigger)).toBe(false);
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
  });

  it("is_left_to_the_ide_when_no_popup_is_open", () => {
    const options = [{ value: "build", label: "build", group: "Build" }];
    render(<SelectOrCustom value="" options={options} ariaLabel="Task" onChange={() => {}} />);
    expect(escape(screen.getByRole("combobox", { name: "Task" }))).toBe(true);
  });
});
