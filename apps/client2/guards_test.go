package main

import (
	"go/ast"
	"go/parser"
	"go/token"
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
		// These commands intentionally launch a file browser, an interactive feedback terminal,
		// or a verified Windows installer update package.
		allowed := relative == "business.go" || relative == "feedback_launch.go" || relative == "update_installer_windows.go"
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
			t.Errorf("%s: desktop subprocess must use a documented allowlist entry", fset.Position(call.Pos()))
			return true
		})
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}
