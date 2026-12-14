# RimHub Resume for RimWorld 1.7

This optional local mod handles the Resume buttons in RimHub. It was compiled against RimWorld 1.7.5028 on Windows. It has not been tested inside a running game. Use a backed-up test colony for the first live run.

1. Extract the RimHubResume folder into the local Mods folder for RimWorld 1.7. About and Assemblies should sit directly inside RimHubResume.
2. Refresh the installed mods in RimHub, activate RimHub Resume and save the order. Keep the rest of the order identical to the save.
3. Select a save under Saves, check the comparison and choose Resume. Hub also offers Resume for the latest readable save.

RimHub checks the game version, launch options, pending changes, saved order, file size and modification time. It refuses conflicts such as an autostart save or a custom save data folder. It sends a hash of the filename and a hash of the content as a one-launch argument. The local mod checks both against the game's own Saves folder. There is no saved request, developer-mode switch or copied autostart file. The game may still prompt for the added mod or stop at its main menu. Steam may ask to confirm the launch arguments.

To remove the integration, deactivate the mod, save the load order, close the game and remove only the RimHubResume folder. Normal play does not require the mod.

## Build

With the .NET 10 SDK, run this from the rimhub directory, pointing RimWorldDir at the folder containing Assembly-CSharp.dll.

    dotnet build resume/RimHubResume.csproj -p:RimWorldDir="D:/Games/RimWorld" -p:BaseIntermediateOutputPath=../target/resume-obj/

The output goes to target/RimHubResume. The game assembly is referenced locally and excluded from the package.
