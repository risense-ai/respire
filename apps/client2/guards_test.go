package main

import (
	"bytes"
	"go/ast"
	"go/constant"
	"go/format"
	"go/parser"
	"go/token"
	"go/types"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"golang.org/x/mod/modfile"
)

func TestNoSQLiteDriverInGoMod(t *testing.T) {
	data, err := os.ReadFile("go.mod")
	if err != nil {
		t.Fatal(err)
	}
	file, err := modfile.Parse("go.mod", data, nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, requirement := range file.Require {
		module := strings.ToLower(requirement.Mod.Path)
		if strings.Contains(module, "sqlite") {
			t.Errorf("Client2 must not require SQLite module %q", requirement.Mod.Path)
		}
	}
}

func parseGuardSource(t *testing.T, path string) (*token.FileSet, *ast.File) {
	t.Helper()
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, path, nil, 0)
	if err != nil {
		t.Fatal(err)
	}
	return fset, file
}

func guardFunction(t *testing.T, file *ast.File, name string) *ast.FuncDecl {
	t.Helper()
	for _, decl := range file.Decls {
		if fn, ok := decl.(*ast.FuncDecl); ok && fn.Name.Name == name {
			return fn
		}
	}
	t.Fatalf("missing function %s", name)
	return nil
}

func guardSource(t *testing.T, node ast.Node) string {
	t.Helper()
	var buffer bytes.Buffer
	if err := format.Node(&buffer, token.NewFileSet(), node); err != nil {
		t.Fatal(err)
	}
	return buffer.String()
}

func configuresPluginCommand(fn *ast.FuncDecl) bool {
	found := false
	ast.Inspect(fn.Body, func(node ast.Node) bool {
		call, ok := node.(*ast.CallExpr)
		if !ok || len(call.Args) != 1 {
			return true
		}
		name, named := call.Fun.(*ast.Ident)
		arg, identified := call.Args[0].(*ast.Ident)
		if named && identified && name.Name == "configurePluginCommand" && arg.Name == "cmd" {
			found = true
		}
		return true
	})
	return found
}

func TestWindowsPluginExecSetsCreateNoWindow(t *testing.T) {
	_, plugins := parseGuardSource(t, "internal/desktop/plugins.go")
	if !configuresPluginCommand(guardFunction(t, plugins, "runPluginCommand")) {
		t.Fatal("runPluginCommand must call configurePluginCommand(cmd)")
	}
	_, windows := parseGuardSource(t, "internal/desktop/plugins_windows.go")
	fn := guardFunction(t, windows, "configurePluginCommand")
	var sysProcAttr, hideWindow, noWindow bool
	checkField := func(name string, value ast.Expr) {
		switch name {
		case "HideWindow":
			hideWindow = hideWindow || guardSource(t, value) == "true"
		case "CreationFlags":
			// Evaluate the expression so masking out CREATE_NO_WINDOW cannot pass.
			expression := strings.ReplaceAll(guardSource(t, value), "windows.CREATE_NO_WINDOW", "0x08000000")
			result, err := types.Eval(token.NewFileSet(), nil, token.NoPos, expression)
			if err == nil && result.Value != nil {
				flags, ok := constant.Uint64Val(result.Value)
				noWindow = noWindow || (ok && flags&0x08000000 != 0)
			}
		}
	}
	ast.Inspect(fn.Body, func(node ast.Node) bool {
		switch node := node.(type) {
		case *ast.AssignStmt:
			for i, left := range node.Lhs {
				if i >= len(node.Rhs) {
					continue
				}
				if field, ok := left.(*ast.SelectorExpr); ok && guardSource(t, field.X) == "cmd.SysProcAttr" {
					checkField(field.Sel.Name, node.Rhs[i])
				}
				if guardSource(t, left) == "cmd.SysProcAttr" {
					if address, ok := node.Rhs[i].(*ast.UnaryExpr); ok && address.Op == token.AND {
						if value, ok := address.X.(*ast.CompositeLit); ok && guardSource(t, value.Type) == "syscall.SysProcAttr" {
							sysProcAttr = true
							for _, element := range value.Elts {
								if field, ok := element.(*ast.KeyValueExpr); ok {
									checkField(guardSource(t, field.Key), field.Value)
								}
							}
						}
					}
				}
			}
		}
		return true
	})
	if !sysProcAttr || !hideWindow || !noWindow {
		t.Fatalf("configurePluginCommand must set syscall.SysProcAttr with HideWindow=true and CREATE_NO_WINDOW: attr=%t hide=%t flags=%t", sysProcAttr, hideWindow, noWindow)
	}
}

func TestNoUnconfiguredExecCommandInDesktop(t *testing.T) {
	root := filepath.Join("internal", "desktop")
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if entry.IsDir() || !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") {
			return nil
		}
		fset, file := parseGuardSource(t, path)
		execName := ""
		for _, spec := range file.Imports {
			importPath, err := strconv.Unquote(spec.Path.Value)
			if err != nil {
				return err
			}
			if importPath == "os/exec" {
				execName = "exec"
				if spec.Name != nil {
					execName = spec.Name.Name
				}
			}
		}
		relative, err := filepath.Rel(root, path)
		if err != nil {
			return err
		}
		// These commands intentionally launch a file browser, an interactive feedback terminal, or query OS fonts.
		allowed := relative == "business.go" || relative == "feedback_launch.go" || relative == "fonts_darwin.go" || relative == "fonts_linux.go"
		var configured *ast.FuncDecl
		if relative == "plugins.go" {
			fn := guardFunction(t, file, "runPluginCommand")
			if configuresPluginCommand(fn) {
				configured = fn
			}
		}
		ast.Inspect(file, func(node ast.Node) bool {
			call, ok := node.(*ast.CallExpr)
			if !ok {
				return true
			}
			isCommand := false
			switch function := call.Fun.(type) {
			case *ast.SelectorExpr:
				pkg, ok := function.X.(*ast.Ident)
				isCommand = ok && pkg.Name == execName && (function.Sel.Name == "Command" || function.Sel.Name == "CommandContext")
			case *ast.Ident:
				isCommand = execName == "." && (function.Name == "Command" || function.Name == "CommandContext")
			}
			if !isCommand || allowed {
				return true
			}
			if configured == nil || call.Pos() < configured.Pos() || call.End() > configured.End() {
				t.Errorf("%s: exec command must use the configured plugin runner or a documented allowlist entry", fset.Position(call.Pos()))
			}
			return true
		})
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}
