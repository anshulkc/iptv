import { Routes } from "@angular/router";
import { BrowseViewComponent } from "./ft/browse/browse-view.component";
import { HomeViewComponent } from "./ft/home/home-view.component";
import { SettingsViewComponent } from "./ft/settings/settings-view.component";
import { SetupViewComponent } from "./ft/setup/setup-view.component";
import { ShellComponent } from "./ft/shell/shell.component";
import { HomeComponent } from "./home/home.component";
import { SettingsComponent } from "./settings/settings.component";
import { SetupComponent } from "./setup/setup.component";

export const routes: Routes = [
  // Screens not rebuilt yet. They keep the old look, outside the new shell.
  { path: "setup", component: SetupViewComponent },
  { path: "legacy/setup", component: SetupComponent },
  { path: "settings", component: SettingsViewComponent },
  { path: "legacy/settings", component: SettingsComponent },
  { path: "legacy", component: HomeComponent },
  // Developer page for the design tokens and spartan/ui setup; not linked from the app.
  {
    path: "ui-kit",
    loadComponent: () => import("./ui-kit/ui-kit.component").then((m) => m.UiKitComponent),
  },
  // The new interface.
  {
    path: "",
    component: ShellComponent,
    children: [
      { path: "", pathMatch: "full", component: HomeViewComponent },
      { path: "live", component: BrowseViewComponent, data: { kind: "live" } },
      { path: "movies", component: BrowseViewComponent, data: { kind: "movie" } },
      { path: "series", component: BrowseViewComponent, data: { kind: "series" } },
    ],
  },
  { path: "**", redirectTo: "" },
];
