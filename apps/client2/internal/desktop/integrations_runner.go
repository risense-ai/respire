package desktop

import (
	"context"
	"errors"
	"fmt"
	"os"
	"runtime"
	"strings"
	"time"

	"respire-client2/internal/host"
)

func (d *desktop) toggleCLIIntegration(ctx context.Context, enable bool) (message string, err error) {
	defer func() { d.integrationAction("cli", enable, err) }()
	step := func(n int, msg string) error { return d.integrationStep(ctx, "cli", "", n, msg) }
	if err := step(15, "Checking embedded CLI..."); err != nil {
		return "", err
	}
	if !enable {
		if err := step(55, "Removing shell PATH entry..."); err != nil {
			return "", err
		}
		if runtime.GOOS == "darwin" {
			_ = host.RemoveUserShellPath()
		}
		if err := step(85, "Saving CLI preference..."); err != nil {
			return "", err
		}
		if err := d.updateIntegrationPrefs(func(p *integrationPrefs) { p.CLIDisabled = true }); err != nil {
			return "", err
		}
		return "CLI disconnected", step(100, "CLI disconnected")
	}
	promo, err := d.m.EnsureEmbeddedBootstrap(ctx)
	if err != nil {
		return "", err
	}
	if err := step(55, "Installing rsrs CLI..."); err != nil {
		return "", err
	}
	if !promo.Found {
		if err := d.m.InstallCLI(ctx); err != nil {
			return "", err
		}
	}
	if err := step(85, "Configuring user PATH..."); err != nil {
		return "", err
	}
	msg := "CLI ready"
	if runtime.GOOS == "darwin" {
		if err := host.ConfigureUserShellPath(); err != nil {
			msg = "CLI ready (manual PATH setup needed)"
		}
	} else if _, lookErr := d.integrations.lookPath("rsrs"); lookErr != nil {
		msg = "CLI ready (manual PATH setup needed)"
	}
	if err := d.updateIntegrationPrefs(func(p *integrationPrefs) { p.CLIDisabled = false }); err != nil {
		return "", err
	}
	return msg, step(100, msg)
}

func (d *desktop) toggleMCPIntegration(ctx context.Context, enable bool) (message string, err error) {
	defer func() { d.integrationAction("mcp", enable, err) }()
	progress := 50
	message = "Enabling local MCP endpoint..."
	if !enable {
		progress, message = 30, "Removing local MCP entries..."
	}
	if err := d.integrationStep(ctx, "mcp", "", progress, message); err != nil {
		return "", err
	}
	if !enable {
		for id := range mcpSpecs {
			if err := ctx.Err(); err != nil {
				return "", err
			}
			if _, err := d.InjectSet(ctx, id, false, false, "mcp"); err != nil {
				return "", err
			}
		}
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	if err := d.updateIntegrationPrefs(func(p *integrationPrefs) { p.MCPEnabled = enable }); err != nil {
		return "", err
	}
	message = "Local MCP enabled"
	if !enable {
		message = "Local MCP disconnected"
	}
	return message, d.integrationStep(ctx, "mcp", "", 100, message)
}

func integrationPluginSpec(id string) (pluginSpec, bool) {
	if repo, ok := hostPluginRepo[id]; ok {
		return pluginByID(repo)
	}
	for _, ph := range pluginOnlyHosts {
		if ph.id == id {
			return pluginByID(ph.repo)
		}
	}
	return pluginSpec{}, false
}

func (d *desktop) setPluginInstalled(ctx context.Context, id string, installed bool) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	return d.updateIntegrationPrefs(func(p *integrationPrefs) {
		if p.InstalledPlugins == nil {
			p.InstalledPlugins = map[string]bool{}
		}
		if p.DisabledPlugins == nil {
			p.DisabledPlugins = map[string]bool{}
		}
		p.InstalledPlugins[id] = installed
		if installed {
			delete(p.DisabledPlugins, id)
		} else {
			p.DisabledPlugins[id] = true
		}
	})
}

func (d *desktop) verifyIntegrationMCP(id string, enable bool) error {
	e, err := d.injectHome()
	if err != nil {
		return err
	}
	status := probeMCP(e, id)
	if status == nil || (enable && status.State != "fresh") || (!enable && status.State != "none" && status.State != "absent") {
		return fmt.Errorf("MCP configuration verification failed for %s", id)
	}
	return nil
}

func (d *desktop) toggleAgentIntegration(ctx context.Context, id string, enable, mirror bool) (message string, err error) {
	defer func() { d.integrationAction(id, enable, err) }()
	step := func(n int, msg string) error { return d.integrationStep(ctx, "agent", id, n, msg) }
	spec, isPlugin := integrationPluginSpec(id)
	if !isPlugin {
		if !hasMCPSpec(id) {
			return "", fmt.Errorf("unknown integration target: %s", id)
		}
		if enable {
			if err := step(25, "Checking configuration file..."); err != nil {
				return "", err
			}
			e, err := d.injectHome()
			if err != nil {
				return "", err
			}
			if _, err := prepareMCPChange(e, id, true); err != nil {
				return "", err
			}
			if err := step(65, "Writing MCP server entry..."); err != nil {
				return "", err
			}
		} else if err := step(40, "Removing MCP server entry..."); err != nil {
			return "", err
		}
		if _, err := d.InjectSet(ctx, id, enable, false, "mcp"); err != nil {
			return "", err
		}
		msg := "Verifying MCP configuration..."
		if !enable {
			msg = "Verifying removal..."
		}
		if err := step(90, msg); err != nil {
			return "", err
		}
		if err := d.verifyIntegrationMCP(id, enable); err != nil {
			return "", err
		}
		msg = "MCP connected"
		if !enable {
			msg = "MCP disconnected"
		}
		if err := d.updateIntegrationPrefs(func(p *integrationPrefs) { p.CLIDisabled = false }); err != nil {
			return "", err
		}
		return msg, step(100, msg)
	}
	path := d.pluginPath(spec.repo)
	auto := pluginAuto(spec.repo)
	if !enable {
		if err := step(30, "Removing Agent integration..."); err != nil {
			return "", err
		}
		if auto && spec.command != "" {
			if _, lookErr := d.integrations.lookPath(spec.command); lookErr == nil {
				removeCtx, cancel := context.WithTimeout(ctx, 15*time.Second)
				env, err := d.m.ProxyEnv(os.Environ())
				if err != nil {
					cancel()
					return "", err
				}
				var removeOut pluginOutput
				for _, command := range pluginRemoveCommands(spec) {
					command.env = env
					if rmErr := runPluginCommand(removeCtx, command, &removeOut); rmErr != nil && !isPluginAlreadyAbsent(rmErr, removeOut.String()) {
						cancel()
						return "", rmErr
					}
				}
				cancel()
			}
		}
		if hasMCPSpec(id) {
			if err := step(70, "Removing MCP configuration..."); err != nil {
				return "", err
			}
			if _, err := d.InjectSet(ctx, id, false, false, "mcp"); err != nil {
				return "", err
			}
			if err := d.verifyIntegrationMCP(id, false); err != nil {
				return "", err
			}
		}
		if err := ctx.Err(); err != nil {
			return "", err
		}
		if !auto {
			if err := os.RemoveAll(path); err != nil {
				return "", err
			}
		}
		if err := d.setPluginInstalled(ctx, id, false); err != nil {
			return "", err
		}
		return "Disconnected", step(100, "Disconnected")
	}
	cliAvailable := true
	if auto {
		_, err := d.integrations.lookPath(spec.command)
		cliAvailable = err == nil
		if !cliAvailable && !hasMCPSpec(id) {
			return "", fmt.Errorf("%s CLI is not installed", spec.command)
		}
	}
	if !auto || (cliAvailable && pluginNeedsGitSource(spec.repo)) {
		msg := "Syncing plugin package..."
		if !auto {
			msg = "Downloading plugin package..."
		}
		if err := step(20, msg); err != nil {
			return "", err
		}
		if err := d.syncPluginSource(ctx, path, spec.repo, mirror); err != nil {
			return "", err
		}
	}
	if !auto {
		if err := step(85, "Verifying plugin package..."); err != nil {
			return "", err
		}
		if !pluginSourceExists(path) {
			return "", errors.New("plugin package is missing")
		}
		if err := d.setPluginInstalled(ctx, id, true); err != nil {
			return "", err
		}
		return "Package ready — load folder in host", step(100, "Package ready — load folder in host")
	}
	if cliAvailable {
		if err := step(60, "Installing plugin via Agent CLI..."); err != nil {
			return "", err
		}
		commands, err := d.pluginCommands(spec, path)
		if err != nil {
			return "", err
		}
		env, err := d.m.ProxyEnv(os.Environ())
		if err != nil {
			return "", err
		}
		installCtx, cancel := context.WithTimeout(ctx, 90*time.Second)
		defer cancel()
		var out pluginOutput
		for _, command := range commands {
			command.env = env
			if err := runPluginCommand(installCtx, command, &out); err != nil {
				return "", err
			}
		}
	}
	if hasMCPSpec(id) {
		if err := step(85, "Writing MCP configuration..."); err != nil {
			return "", err
		}
		if _, err := d.InjectSet(ctx, id, true, false, "mcp"); err != nil {
			return "", err
		}
	}
	if err := step(95, "Verifying installation..."); err != nil {
		return "", err
	}
	if cliAvailable && pluginNeedsGitSource(spec.repo) && !pluginSourceExists(path) {
		return "", errors.New("plugin package is missing")
	}
	if hasMCPSpec(id) {
		if err := d.verifyIntegrationMCP(id, true); err != nil {
			return "", err
		}
	}
	if err := d.setPluginInstalled(ctx, id, true); err != nil {
		return "", err
	}
	return "Plugin connected", step(100, "Plugin connected")
}

func isPluginAlreadyAbsent(err error, output string) bool {
	text := strings.ToLower(err.Error() + "\n" + output)
	for _, needle := range []string{"not found", "not installed", "no plugin", "err_pnpm_no_importer_manifest_found", "unknown plugin"} {
		if strings.Contains(text, needle) {
			return true
		}
	}
	return false
}
