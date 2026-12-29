import React, { useState } from "react";
import { Bookmark, Plus, Trash2, X } from "lucide-react";
import type { OutputProfile } from "../../types/audio";

interface ProfilesPopoverProps {
  profiles: OutputProfile[];
  activeProfileId: string | null;
  onSave: (name: string) => void;
  onLoad: (profileId: string) => void;
  onDelete: (profileId: string) => void;
  onClose: () => void;
}

export function ProfilesPopover({
  profiles,
  activeProfileId,
  onSave,
  onLoad,
  onDelete,
  onClose,
}: ProfilesPopoverProps) {
  const [name, setName] = useState("");

  const handleSave = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) return;
    onSave(trimmed);
    setName("");
  };

  return (
    <div
      className="fixed inset-0 z-40 flex items-start justify-end p-3 pt-14 bg-black/25"
      onClick={onClose}
    >
      <div
        className="w-72 rounded-xl bg-surface border border-border-strong shadow-xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-3 py-2.5 border-b border-border">
          <div className="flex items-center gap-1.5 text-[12px] font-semibold text-fg">
            <Bookmark className="w-3.5 h-3.5 text-accent" />
            Output Profiles
          </div>
          <button
            type="button"
            aria-label="Close profiles"
            onClick={onClose}
            className="p-1 rounded text-fg-subtle hover:text-fg hover:bg-surface-hover"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>

        <form onSubmit={handleSave} className="p-2.5 border-b border-border flex gap-1.5">
          <input
            type="text"
            value={name}
            maxLength={64}
            onChange={(e) => setName(e.target.value)}
            placeholder="Save current setup as..."
            className="flex-1 min-w-0 rounded-lg border border-border-strong bg-bg px-2.5 py-1.5 text-[12px] text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent"
          />
          <button
            type="submit"
            disabled={!name.trim()}
            className="px-2.5 py-1.5 rounded-lg bg-accent hover:bg-accent-hover disabled:opacity-40 text-white text-[12px] font-medium flex items-center gap-1"
          >
            <Plus className="w-3.5 h-3.5" />
            Save
          </button>
        </form>

        <div className="max-h-56 overflow-y-auto mo-scroll p-1.5">
          {profiles.length === 0 ? (
            <p className="text-[11px] text-fg-subtle text-center py-4 px-2">
              No saved profiles yet. Save your active devices, volumes, and delays for quick switching.
            </p>
          ) : (
            profiles.map((profile) => {
              const selectedCount = Object.values(profile.devices).filter((d) => d.selected).length;
              const isActive = profile.id === activeProfileId;
              return (
                <div
                  key={profile.id}
                  className={`flex items-center justify-between gap-2 rounded-lg px-2 py-1.5 transition-colors ${
                    isActive ? "bg-accent-soft/60" : "hover:bg-surface-hover"
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => {
                      onLoad(profile.id);
                      onClose();
                    }}
                    className="flex-1 min-w-0 text-left"
                  >
                    <div
                      className={`text-[12px] font-medium truncate ${
                        isActive ? "text-accent" : "text-fg"
                      }`}
                    >
                      {profile.name}
                    </div>
                    <div className="text-[10px] text-fg-subtle">
                      {selectedCount} device{selectedCount === 1 ? "" : "s"}
                    </div>
                  </button>
                  <button
                    type="button"
                    aria-label={`Delete profile ${profile.name}`}
                    onClick={() => onDelete(profile.id)}
                    className="p-1 rounded text-fg-subtle hover:text-danger hover:bg-danger/10"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
}
