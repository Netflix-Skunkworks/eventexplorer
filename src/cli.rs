// Copyright 2026 Netflix, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Thin entry point for the `elog_cli` binary. All command logic lives in
//! the library's [`event_explorer::cli`] module so it can be unit/golden
//! tested without spawning a process.

#[global_allocator]
static ALLOC: event_explorer::cli::budget::BudgetAlloc = event_explorer::cli::budget::BudgetAlloc;

fn main() {
    event_explorer::cli::run();
}
