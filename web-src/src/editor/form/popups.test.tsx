// Popups inside the dialog page: they escape the tables' clipping and take Escape for themselves,
// so the IDE (which closes the dialog on an Escape the page leaves alone) keeps the dialog open.
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { HttpHeadersEditor } from "./HttpHeadersEditor";
import { EnvFilePreviewDialog } from "./EnvFilePreviewDialog";
import { SelectOrCustom } from "./SelectOrCustom";
import { Field } from "./Field";
import type { FormField } from "../../shared/formSchema";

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
    const trigger = screen.getByRole("button", { name: "Task" });
    fireEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(escape(trigger)).toBe(false);
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
  });

  it("is_left_to_the_ide_when_no_popup_is_open", () => {
    const options = [{ value: "build", label: "build", group: "Build" }];
    render(<SelectOrCustom value="" options={options} ariaLabel="Task" onChange={() => {}} />);
    expect(escape(screen.getByRole("button", { name: "Task" }))).toBe(true);
  });
});

describe("a required select-or-custom field", () => {
  const field = (options: Array<{ value: string; label: string; group?: string }>): FormField =>
    ({ kind: "selectOrCustom", key: "typeOptions.task", label: "Task", required: true, options });
  const renderField = (f: FormField, value: string) =>
    render(<Field field={f} values={{ typeOptions: { task: value } }} onChange={() => {}} />);

  it("marks_its_native_select_required", () => {
    renderField(field([{ value: "build", label: "build" }]), "build");
    const select = screen.getByRole("combobox", { name: "Task" });
    expect(select.tagName).toBe("SELECT");
    expect(select.getAttribute("aria-required")).toBe("true");
  });

  it("marks_its_custom_text_input_required", () => {
    renderField(field([{ value: "build", label: "build" }]), "my-task");
    const input = screen.getByRole("textbox", { name: "Task" });
    expect(input.getAttribute("aria-required")).toBe("true");
  });

  it("describes_its_dropdown_button_as_required", () => {
    renderField(field([{ value: "build", label: "build", group: "Build" }]), "");
    const trigger = screen.getByRole("button", { name: "Task" });
    expect(trigger.getAttribute("aria-haspopup")).toBe("listbox");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(trigger.getAttribute("aria-required")).toBeNull();
    const described = document.getElementById(trigger.getAttribute("aria-describedby") ?? "");
    expect(described?.textContent).toBe("Required");
    expect(described?.className).toBe("rcm-sr-only");
  });

  it("does_not_describe_an_optional_dropdown_button", () => {
    const optional = { ...field([{ value: "build", label: "build", group: "Build" }]), required: false } as FormField;
    renderField(optional, "");
    expect(screen.getByRole("button", { name: "Task" }).getAttribute("aria-describedby")).toBeNull();
  });
});
