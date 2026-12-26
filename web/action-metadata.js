// Monaco's built-in editor-action metadata (`ICommandMetadata`):
// the description (a plain string or an `ILocalizedString`) and
// argument schemas each action registers with, by action id.
// Actions not listed register no metadata.

export const ACTION_METADATA = {
  "editor.action.selectToBracket": {
    "description": {
      "value": "Select the text inside and including the brackets or curly braces",
      "original": "Select the text inside and including the brackets or curly braces"
    },
    "args": [
      {
        "name": "args",
        "schema": {
          "type": "object",
          "properties": {
            "selectBrackets": {
              "type": "boolean",
              "default": true
            }
          }
        }
      }
    ]
  },
  "editor.action.pasteAs": {
    "description": "Paste as",
    "args": [
      {
        "name": "args",
        "schema": {
          "oneOf": [
            {
              "type": "object",
              "required": [
                "kind"
              ],
              "properties": {
                "kind": {
                  "type": "string",
                  "description": "The kind of the paste edit to try pasting with.\nIf there are multiple edits for this kind, the editor will show a picker. If there are no edits of this kind, the editor will show an error message."
                }
              }
            },
            {
              "type": "object",
              "required": [
                "preferences"
              ],
              "properties": {
                "preferences": {
                  "type": "array",
                  "description": "List of preferred paste edit kind to try applying.\nThe first edit matching the preferences will be applied.",
                  "items": {
                    "type": "string"
                  }
                }
              }
            }
          ]
        }
      }
    ]
  },
  "editor.actions.findWithArgs": {
    "description": "Open a new In-Editor Find Widget.",
    "args": [
      {
        "name": "Open a new In-Editor Find Widget args",
        "schema": {
          "properties": {
            "searchString": {
              "type": "string"
            },
            "replaceString": {
              "type": "string"
            },
            "isRegex": {
              "type": "boolean"
            },
            "matchWholeWord": {
              "type": "boolean"
            },
            "isCaseSensitive": {
              "type": "boolean"
            },
            "preserveCase": {
              "type": "boolean"
            },
            "findInSelection": {
              "type": "boolean"
            }
          }
        }
      }
    ]
  },
  "editor.unfold": {
    "description": "Unfold the content in the editor",
    "args": [
      {
        "name": "Unfold editor argument",
        "description": "Property-value pairs that can be passed through this argument:\n\t\t\t\t\t\t* 'levels': Number of levels to unfold. If not set, defaults to 1.\n\t\t\t\t\t\t* 'direction': If 'up', unfold given number of levels up otherwise unfolds down.\n\t\t\t\t\t\t* 'selectionLines': Array of the start lines (0-based) of the editor selections to apply the unfold action to. If not set, the active selection(s) will be used.\n\t\t\t\t\t\t",
        "schema": {
          "type": "object",
          "properties": {
            "levels": {
              "type": "number",
              "default": 1
            },
            "direction": {
              "type": "string",
              "enum": [
                "up",
                "down"
              ],
              "default": "down"
            },
            "selectionLines": {
              "type": "array",
              "items": {
                "type": "number"
              }
            }
          }
        }
      }
    ]
  },
  "editor.fold": {
    "description": "Fold the content in the editor",
    "args": [
      {
        "name": "Fold editor argument",
        "description": "Property-value pairs that can be passed through this argument:\n\t\t\t\t\t\t\t* 'levels': Number of levels to fold.\n\t\t\t\t\t\t\t* 'direction': If 'up', folds given number of levels up otherwise folds down.\n\t\t\t\t\t\t\t* 'selectionLines': Array of the start lines (0-based) of the editor selections to apply the fold action to. If not set, the active selection(s) will be used.\n\t\t\t\t\t\t\tIf no levels or direction is set, folds the region at the locations or if already collapsed, the first uncollapsed parent instead.\n\t\t\t\t\t\t",
        "schema": {
          "type": "object",
          "properties": {
            "levels": {
              "type": "number"
            },
            "direction": {
              "type": "string",
              "enum": [
                "up",
                "down"
              ]
            },
            "selectionLines": {
              "type": "array",
              "items": {
                "type": "number"
              }
            }
          }
        }
      }
    ]
  },
  "editor.action.inlineSuggest.trigger": {
    "description": "Triggers an inline suggestion in the editor.",
    "args": [
      {
        "name": "args",
        "description": "Options for triggering inline suggestions.",
        "isOptional": true,
        "schema": {
          "oneOf": [
            {
              "type": "object",
              "properties": {
                "showNoResultNotification": {
                  "type": "boolean"
                },
                "providerId": {
                  "$ref": "vscode://schemas/inlineCompletionProviderIdArgs"
                },
                "explicit": {
                  "type": "boolean"
                },
                "changeHintData": {}
              }
            }
          ]
        }
      }
    ]
  },
  "editor.action.showHover": {
    "description": {
      "value": "Show or focus the editor hover which shows documentation, references, and other content for a symbol at the current cursor position.",
      "original": "Show or focus the editor hover which shows documentation, references, and other content for a symbol at the current cursor position."
    },
    "args": [
      {
        "name": "args",
        "schema": {
          "type": "object",
          "properties": {
            "focus": {
              "description": "Controls if and when the hover should take focus upon being triggered by this action.",
              "enum": [
                "noAutoFocus",
                "focusIfVisible",
                "autoFocusImmediately"
              ],
              "enumDescriptions": [
                "The hover will not automatically take focus.",
                "The hover will take focus only if it is already visible.",
                "The hover will automatically take focus when it appears."
              ],
              "default": "focusIfVisible"
            }
          }
        }
      }
    ]
  },
  "editor.action.showDefinitionPreviewHover": {
    "description": {
      "value": "Show the definition preview hover in the editor.",
      "original": "Show the definition preview hover in the editor."
    }
  },
  "editor.action.scrollUpHover": {
    "description": {
      "value": "Scroll up the editor hover.",
      "original": "Scroll up the editor hover."
    }
  },
  "editor.action.scrollDownHover": {
    "description": {
      "value": "Scroll down the editor hover.",
      "original": "Scroll down the editor hover."
    }
  },
  "editor.action.scrollLeftHover": {
    "description": {
      "value": "Scroll left the editor hover.",
      "original": "Scroll left the editor hover."
    }
  },
  "editor.action.scrollRightHover": {
    "description": {
      "value": "Scroll right the editor hover.",
      "original": "Scroll right the editor hover."
    }
  },
  "editor.action.pageUpHover": {
    "description": {
      "value": "Page up the editor hover.",
      "original": "Page up the editor hover."
    }
  },
  "editor.action.pageDownHover": {
    "description": {
      "value": "Page down the editor hover.",
      "original": "Page down the editor hover."
    }
  },
  "editor.action.goToTopHover": {
    "description": {
      "value": "Go to the top of the editor hover.",
      "original": "Go to the top of the editor hover."
    }
  },
  "editor.action.goToBottomHover": {
    "description": {
      "value": "Go to the bottom of the editor hover.",
      "original": "Go to the bottom of the editor hover."
    }
  },
  "editor.action.indentationToSpaces": {
    "description": {
      "value": "Convert the tab indentation to spaces.",
      "original": "Convert the tab indentation to spaces."
    }
  },
  "editor.action.indentationToTabs": {
    "description": {
      "value": "Convert the spaces indentation to tabs.",
      "original": "Convert the spaces indentation to tabs."
    }
  },
  "editor.action.indentUsingTabs": {
    "description": {
      "value": "Use indentation with tabs.",
      "original": "Use indentation with tabs."
    }
  },
  "editor.action.indentUsingSpaces": {
    "description": {
      "value": "Use indentation with spaces.",
      "original": "Use indentation with spaces."
    }
  },
  "editor.action.changeTabDisplaySize": {
    "description": {
      "value": "Change the space size equivalent of the tab.",
      "original": "Change the space size equivalent of the tab."
    }
  },
  "editor.action.detectIndentation": {
    "description": {
      "value": "Detect the indentation from content.",
      "original": "Detect the indentation from content."
    }
  },
  "editor.action.reindentlines": {
    "description": {
      "value": "Reindent the lines of the editor.",
      "original": "Reindent the lines of the editor."
    }
  },
  "editor.action.reindentselectedlines": {
    "description": {
      "value": "Reindent the selected lines of the editor.",
      "original": "Reindent the selected lines of the editor."
    }
  },
  "editor.action.focusNextCursor": {
    "description": "Focuses the next cursor",
    "args": []
  },
  "editor.action.focusPreviousCursor": {
    "description": "Focuses the previous cursor",
    "args": []
  },
  "deleteInsideWord": {
    "description": {
      "value": "Delete the word at the cursor",
      "original": "Delete the word at the cursor"
    },
    "args": [
      {
        "name": "args",
        "schema": {
          "type": "object",
          "properties": {
            "onlyWord": {
              "type": "boolean",
              "default": false,
              "description": "Delete only the word and leave surrounding whitespace"
            }
          }
        }
      }
    ]
  },
  "editor.action.refactor": {
    "description": "Refactor...",
    "args": [
      {
        "name": "args",
        "schema": {
          "type": "object",
          "defaultSnippets": [
            {
              "body": {
                "kind": ""
              }
            }
          ],
          "properties": {
            "kind": {
              "type": "string",
              "description": "Kind of the code action to run."
            },
            "apply": {
              "type": "string",
              "description": "Controls when the returned actions are applied.",
              "default": "ifSingle",
              "enum": [
                "first",
                "ifSingle",
                "never"
              ],
              "enumDescriptions": [
                "Always apply the first returned code action.",
                "Apply the first returned code action if it is the only one.",
                "Do not apply the returned code actions."
              ]
            },
            "preferred": {
              "type": "boolean",
              "default": false,
              "description": "Controls if only preferred code actions should be returned."
            }
          }
        }
      }
    ]
  },
  "editor.action.sourceAction": {
    "description": "Source Action...",
    "args": [
      {
        "name": "args",
        "schema": {
          "type": "object",
          "defaultSnippets": [
            {
              "body": {
                "kind": ""
              }
            }
          ],
          "properties": {
            "kind": {
              "type": "string",
              "description": "Kind of the code action to run."
            },
            "apply": {
              "type": "string",
              "description": "Controls when the returned actions are applied.",
              "default": "ifSingle",
              "enum": [
                "first",
                "ifSingle",
                "never"
              ],
              "enumDescriptions": [
                "Always apply the first returned code action.",
                "Apply the first returned code action if it is the only one.",
                "Do not apply the returned code actions."
              ]
            },
            "preferred": {
              "type": "boolean",
              "default": false,
              "description": "Controls if only preferred code actions should be returned."
            }
          }
        }
      }
    ]
  },
  "editor.action.organizeImports": {
    "description": {
      "value": "Organize imports in the current file. Also called 'Optimize Imports' by some tools",
      "original": "Organize imports in the current file. Also called 'Optimize Imports' by some tools"
    }
  },
  "editor.action.hideColorPicker": {
    "description": {
      "value": "Hide the standalone color picker.",
      "original": "Hide the standalone color picker."
    }
  },
  "editor.action.insertColorWithStandaloneColorPicker": {
    "description": {
      "value": "Insert hex/rgb/hsl colors with the focused standalone color picker.",
      "original": "Insert hex/rgb/hsl colors with the focused standalone color picker."
    }
  }
};
