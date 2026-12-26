package desktop

import "respire-client2/internal/i18n"

import "errors"

func (d *desktop) chooseFile(kind string) (string, error) {
	switch kind {
	case "directory":
		return d.app.Dialog.OpenFile().SetTitle(i18n.Message5fe04bd62763d02a).CanChooseDirectories(true).CanChooseFiles(false).AttachToWindow(d.window).PromptForSingleSelection()
	case "import":
		return d.app.Dialog.OpenFile().SetTitle(i18n.Messagebb6b8ef838716c2b).AddFilter(i18n.Message97f698e0b9af9922, memoryJSONFilter(kind)).AttachToWindow(d.window).PromptForSingleSelection()
	case "export":
		return d.app.Dialog.SaveFile().SetMessage(i18n.Messaged40520260c4ea876).SetFilename("respire-memories.json").AddFilter(i18n.Message97f698e0b9af9922, memoryJSONFilter(kind)).AttachToWindow(d.window).PromptForSingleSelection()
	case "keys":
		return d.app.Dialog.SaveFile().SetMessage(i18n.Messageb0a5f7f526c98c55).SetFilename("respire-keys.txt").AddFilter(i18n.Message5dc1f920f6c8ef19, "*.txt").AttachToWindow(d.window).PromptForSingleSelection()
	case "diagnostics-export":
		return d.app.Dialog.SaveFile().SetMessage(i18n.Messaged2fa28ffbe6597d0).SetFilename("respire-diagnostics.json").AddFilter(i18n.Message6752caab44e8356e, "*.json").AttachToWindow(d.window).PromptForSingleSelection()
	default:
		return "", errors.New(i18n.Message3b89864e99693678)
	}
}

// Portable memory import and export share the same plaintext JSON format.
func memoryJSONFilter(kind string) string {
	switch kind {
	case "import", "export":
		return "*.json"
	default:
		return ""
	}
}
