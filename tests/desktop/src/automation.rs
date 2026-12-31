// SPDX-License-Identifier: GPL-3.0-or-later
//! Read the accessibility tree in the process which owns the private desktop.
use ::windows::Win32::{
    Foundation::HWND,
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::*,
};
use ::windows::core::Result;
use serde_json::{Value, json};

pub struct Apartment;
impl Apartment {
    pub fn open() -> Result<Self> {
        // The driver uses only this thread. Release COM after all UIA objects.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

pub struct Automation {
    api: IUIAutomation,
    condition: IUIAutomationCondition,
    cache: IUIAutomationCacheRequest,
}

impl Automation {
    pub fn new(_apartment: &Apartment) -> Result<Self> {
        // SAFETY: a single COM apartment lives through the request loop.
        unsafe {
            let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let condition = api.CreateTrueCondition()?;
            let cache = api.CreateCacheRequest()?;
            for property in [
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_NativeWindowHandlePropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            Ok(Self {
                api,
                condition,
                cache,
            })
        }
    }

    pub fn elements(&self, handle: usize) -> Result<Value> {
        // SAFETY: callers pass the currently selected test window or its popup.
        // Cache the properties in one query to avoid races during GPUI reflow.
        unsafe {
            let root = self.api.ElementFromHandle(HWND(handle as _))?;
            let nodes =
                root.FindAllBuildCache(TreeScope_Descendants, &self.condition, &self.cache)?;
            let mut items = Vec::new();
            for index in 0..nodes.Length()? {
                let Ok(node) = nodes.GetElement(index) else {
                    continue;
                };
                let (Ok(bounds), Ok(name), Ok(kind), Ok(enabled)) = (
                    node.CachedBoundingRectangle(),
                    node.CachedName(),
                    node.CachedControlType(),
                    node.CachedIsEnabled(),
                ) else {
                    continue;
                };
                let kind = if kind == UIA_ButtonControlTypeId {
                    "ControlType.Button"
                } else if kind == UIA_MenuItemControlTypeId {
                    "ControlType.MenuItem"
                } else if kind == UIA_CheckBoxControlTypeId {
                    "ControlType.CheckBox"
                } else if kind == UIA_TextControlTypeId {
                    "ControlType.Text"
                } else {
                    "ControlType.Other"
                };
                let hwnd = node.CachedNativeWindowHandle().unwrap_or_default();
                let width = bounds.right.saturating_sub(bounds.left);
                let height = bounds.bottom.saturating_sub(bounds.top);
                items.push(json!({
                    "Name":name.to_string(),"Type":kind,"Enabled":enabled.as_bool(),
                    "Handle":hwnd.0 as usize,"Width":width,"Height":height,
                    "X":bounds.left.saturating_add(width/2),"Y":bounds.top.saturating_add(height/2)
                }));
            }
            Ok(Value::Array(items))
        }
    }
}
