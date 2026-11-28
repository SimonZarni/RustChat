import type { Theme } from '../../lib/useTheme'

export function AppearanceSection({ theme, onThemeChange }: { theme: Theme; onThemeChange: (theme: Theme) => void }) {
  return (
    <div className="settings-card">
      <label>Theme
        <select aria-label="Theme" value={theme} onChange={(event) => onThemeChange(event.target.value as Theme)}>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
        </select>
      </label>
      <p className="muted">Your choice is remembered in this browser.</p>
    </div>
  )
}
