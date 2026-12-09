"""Tool models carried across the OScode Bridge."""

from typing import Any

from pydantic import BaseModel, ConfigDict, Field


class ToolDefinition(BaseModel):
    model_config = ConfigDict(frozen=True, extra="forbid")
    name: str
    source: str
    description: str
    parameters: dict[str, Any]


class ToolResult(BaseModel):
    model_config = ConfigDict(frozen=True, extra="forbid")
    name: str
    source: str
    status: str
    output: dict[str, Any] = Field(default_factory=dict)
    error: dict[str, Any] | None = None
